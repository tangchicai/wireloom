using System.Text.Json;
using TUnit.Assertions;
using TUnit.Assertions.Extensions;
using TUnit.Core;
using WireLoom.Avalonia.Forza;
using WireLoom.Avalonia.Ui;
using WireLoom.Avalonia.ViewModels;

namespace WireLoom.Avalonia.Tests;

public sealed class UiLocalizationAndMarkdownTests
{
    [Test]
    public async Task SimplifiedChineseLocaleDetection_MatchesSpec()
    {
        await Assert.That(UiStrings.IsSimplifiedChineseTag("zh_CN.UTF-8")).IsTrue();
        await Assert.That(UiStrings.IsSimplifiedChineseTag("zh-Hans-CN")).IsTrue();
        await Assert.That(UiStrings.IsSimplifiedChineseTag("zh-SG")).IsTrue();
        await Assert.That(UiStrings.IsSimplifiedChineseTag("zh_TW.UTF-8")).IsFalse();
        await Assert.That(UiStrings.IsSimplifiedChineseTag("zh-Hant-HK")).IsFalse();
        await Assert.That(UiStrings.IsSimplifiedChineseTag("en_US.UTF-8")).IsFalse();
        await Assert.That(UiStrings.IsSimplifiedChineseTag("ja_JP.UTF-8")).IsFalse();
    }

    [Test]
    public async Task MarkdownParser_ParsesMultilineAndCodeBlocks()
    {
        string md = "Line 1\nLine 2 **bold** `code`\n```rust\nfn main() {}\n```\n> quote line\n- bullet";
        List<MdBlock> blocks = MarkdownRenderer.Parse(md);
        await Assert.That(blocks.Count).IsEqualTo(4);
        await Assert.That(blocks[0].Kind).IsEqualTo(MdBlockKind.Paragraph);
        await Assert.That(blocks[1].Kind).IsEqualTo(MdBlockKind.CodeBlock);
        await Assert.That(blocks[1].Language).IsEqualTo("rust");
        await Assert.That(blocks[1].Text).IsEqualTo("fn main() {}");
        await Assert.That(blocks[2].Kind).IsEqualTo(MdBlockKind.Quote);
        await Assert.That(blocks[3].Kind).IsEqualTo(MdBlockKind.ListItem);
    }

    [Test]
    public async Task MarkdownParser_ParsesHeadings()
    {
        List<MdBlock> blocks = MarkdownRenderer.Parse("# Title\n## Subtitle\nBody");
        await Assert.That(blocks.Count).IsEqualTo(3);
        await Assert.That(blocks[0].Kind).IsEqualTo(MdBlockKind.Heading);
        await Assert.That(blocks[0].Language).IsEqualTo("1");
        await Assert.That(blocks[0].Text).IsEqualTo("Title");
        await Assert.That(blocks[1].Kind).IsEqualTo(MdBlockKind.Heading);
        await Assert.That(blocks[1].Language).IsEqualTo("2");
        await Assert.That(blocks[1].Text).IsEqualTo("Subtitle");
        await Assert.That(blocks[2].Kind).IsEqualTo(MdBlockKind.Paragraph);
    }

    [Test]
    public async Task ThemeTokens_ContrastRuleAndDecoupledAvatars()
    {
        ThemeTokens amber = ThemeTokens.FromHex("#FACC15");
        await Assert.That(amber.AccentPrimary).IsEqualTo("#FACC15");
        await Assert.That(amber.AccentFg).IsEqualTo("#000000");

        ThemeTokens frost = ThemeTokens.FromHex("#F4F4F5");
        await Assert.That(frost.AccentFg).IsEqualTo("#000000");

        ThemeTokens indigo = ThemeTokens.FromHex("#4F46E5");
        await Assert.That(indigo.AccentFg).IsEqualTo("#FFFFFF");

        ThemeTokens crimson = ThemeTokens.FromHex("#E11D48");
        await Assert.That(crimson.AccentFg).IsEqualTo("#FFFFFF");

        // Avatar background is deterministic and decoupled from theme accent
        string avA1 = ThemeTokens.AvatarBgForSeed("peer-alice-123");
        string avA2 = ThemeTokens.AvatarBgForSeed("peer-alice-123");
        await Assert.That(avA1).IsEqualTo(avA2);
        await Assert.That(avA1.StartsWith('#')).IsTrue();
    }

    [Test]
    public async Task UiStateStore_PreservesUnknownExtensionDataAndClampsLayout()
    {
        string raw = """
        {
          "language": "zh-Hans",
          "left_pane_width": 999.0,
          "right_pane_width": 100.0,
          "forza_split_ratio": 0.99,
          "future_rust_key": "keep_me_intact",
          "channel_scroll": {
            "general": {
              "at_bottom": false,
              "fraction": 0.42,
              "custom_anchor_meta": 123
            }
          }
        }
        """;
        UiStateModel loaded = UiStateStore.Deserialize(raw);
        await Assert.That(loaded.LeftPaneWidth).IsEqualTo(380.0);
        await Assert.That(loaded.RightPaneWidth).IsEqualTo(280.0);
        await Assert.That(loaded.ForzaSplitRatio).IsEqualTo(0.80);

        string roundtripped = UiStateStore.Serialize(loaded);
        using JsonDocument doc = JsonDocument.Parse(roundtripped);
        await Assert.That(doc.RootElement.GetProperty("future_rust_key").GetString()).IsEqualTo("keep_me_intact");
        await Assert.That(doc.RootElement.GetProperty("channel_scroll").GetProperty("general").GetProperty("custom_anchor_meta").GetInt32()).IsEqualTo(123);
    }

    [Test]
    public async Task ForzaDrivers_InPlaceDiffingPreservesExistingInstances()
    {
        await using var vm = new MainWindowViewModel("/tmp/nonexistent-test.sock");
        var d1 = new ForzaDriverSummary(0, "drv-a", "Alice", "GT3 RS", "FH6", 120f, 75f, false, true, true);
        var d2 = new ForzaDriverSummary(1, "drv-b", "Bob", "918 Spyder", "FH6", 110f, 68f, false, true, false);
        vm.ApplyForzaHeaderTelemetry(new ForzaHeaderTelemetryUpdate(
            "S2", "#1D4ED8", "998", "GT3 RS", "520 HP", 1001, "drv-a", "Alice",
            "P1", "1", "80%", "1.2 km", "LIVE", "#15803D", "60Hz", [d1, d2]));

        await Assert.That(vm.ForzaDrivers.Count).IsEqualTo(2);
        ForzaDriverPillRow firstRef = vm.ForzaDrivers[0];

        var d1Updated = new ForzaDriverSummary(0, "drv-a", "Alice", "GT3 RS", "FH6", 240f, 149f, false, true, true);
        vm.ApplyForzaHeaderTelemetry(new ForzaHeaderTelemetryUpdate(
            "S2", "#1D4ED8", "998", "GT3 RS", "520 HP", 1001, "drv-a", "Alice",
            "P1", "1", "79%", "1.5 km", "LIVE", "#15803D", "60Hz", [d1Updated, d2]));

        await Assert.That(vm.ForzaDrivers.Count).IsEqualTo(2);
        await Assert.That(ReferenceEquals(vm.ForzaDrivers[0], firstRef)).IsTrue();
        await Assert.That(vm.ForzaDrivers[0].SpeedText).Contains("240");
    }

    [Test]
    public async Task MenuSchemaV110_InvariantsHold()
    {
        string? dir = AppContext.BaseDirectory;
        string? schemaPath = null;
        while (!string.IsNullOrEmpty(dir))
        {
            string cand = Path.Combine(dir, "ui-spec", "menu_schema.json");
            if (File.Exists(cand)) { schemaPath = cand; break; }
            dir = Directory.GetParent(dir)?.FullName;
        }
        await Assert.That(schemaPath).IsNotNull();
        using JsonDocument doc = JsonDocument.Parse(File.ReadAllText(schemaPath!));
        await Assert.That(doc.RootElement.GetProperty("$schema_version").GetString()).IsEqualTo("1.1.0");
        JsonElement items = doc.RootElement.GetProperty("items");
        await Assert.That(items.GetArrayLength()).IsEqualTo(109);
        var ids = new HashSet<string>(StringComparer.Ordinal);
        int dangerCount = 0;
        foreach (JsonElement item in items.EnumerateArray())
        {
            string id = item.GetProperty("action_id").GetString()!;
            await Assert.That(ids.Add(id)).IsTrue();
            if (item.TryGetProperty("danger", out JsonElement d) && d.GetBoolean())
            {
                dangerCount++;
                await Assert.That(item.GetProperty("confirm_required").GetBoolean()).IsTrue();
            }
        }
        await Assert.That(dangerCount).IsEqualTo(6);
    }

    [Test]
    public async Task WindowState_ResolveBounds_RecoversOffScreenAndPreservesMultiMonitor()
    {
        (double X, double Y, double W, double H)[] twoMonitors =
        [
            (0, 0, 1920, 1040),
            (1920, 0, 2560, 1400)
        ];
        var savedOnSecondary = new WindowStateModel { Width = 1360, Height = 880, X = 2100, Y = 120, Maximized = false };

        var (pos1, w1, h1) = UiStateModel.ResolveWindowBounds(savedOnSecondary, twoMonitors);
        await Assert.That(pos1).IsNotNull();
        await Assert.That(pos1!.Value.X).IsEqualTo(2100);
        await Assert.That(pos1!.Value.Y).IsEqualTo(120);
        await Assert.That(w1).IsEqualTo(1360);
        await Assert.That(h1).IsEqualTo(880);

        // Secondary unplugged -> centered on primary
        var (pos2, w2, h2) = UiStateModel.ResolveWindowBounds(savedOnSecondary, [twoMonitors[0]]);
        await Assert.That(pos2).IsNotNull();
        await Assert.That(pos2!.Value.X).IsEqualTo(280);
        await Assert.That(pos2!.Value.Y).IsEqualTo(80);
        await Assert.That(w2).IsEqualTo(1360);
        await Assert.That(h2).IsEqualTo(880);

        // Linux Wayland (null X/Y) keeps null position
        var wayland = new WindowStateModel { Width = 1440, Height = 900, X = null, Y = null, Maximized = true };
        var (pos3, w3, h3) = UiStateModel.ResolveWindowBounds(wayland, [twoMonitors[0]]);
        await Assert.That(pos3).IsNull();
        await Assert.That(w3).IsEqualTo(1440);
        await Assert.That(h3).IsEqualTo(900);
    }

    [Test]
    public async Task NativeNotifier_GroupKey_IsCompactAndDeterministic()
    {
        string k1 = NativeNotifier.SanitizeChannelGroupKey("general");
        string k2 = NativeNotifier.SanitizeChannelGroupKey("general");
        string k3 = NativeNotifier.SanitizeChannelGroupKey("中文频道-长名称-1234567890");
        await Assert.That(k1).IsEqualTo(k2);
        await Assert.That(k1).IsNotEqualTo(k3);
        await Assert.That(k1.Length).IsLessThanOrEqualTo(16);
        await Assert.That(k3.Length).IsLessThanOrEqualTo(16);
    }
}

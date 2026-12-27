using TUnit.Assertions;
using TUnit.Assertions.Extensions;
using TUnit.Core;
using WireLoom.Avalonia.Ui;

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
}

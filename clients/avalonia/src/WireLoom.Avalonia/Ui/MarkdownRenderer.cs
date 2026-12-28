using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Documents;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Media;

namespace WireLoom.Avalonia.Ui;

public enum MdBlockKind
{
    Paragraph,
    CodeBlock,
    Quote,
    ListItem
}

public sealed record MdBlock(MdBlockKind Kind, string Text, string Language = "");

/// <summary>
/// Lightweight Markdown parser + Avalonia SelectableTextBlock renderer supporting:
/// - Multi-line paragraphs
/// - Fenced code blocks (```lang ... ```) with monospace selectable card + Copy Code button
/// - Blockquotes (> ...) and bullet/ordered list items
/// - Inline **bold**, *italic*, ~~strikethrough~~, and `inline code`
/// </summary>
public static class MarkdownRenderer
{
    private static readonly FontFamily MonoFont = new("JetBrains Mono, Cascadia Mono, Fira Code, DejaVu Sans Mono, Consolas, monospace");
    private static readonly IBrush TextBrush = new SolidColorBrush(Color.Parse("#E2E8F0"));
    private static readonly IBrush QuoteTextBrush = new SolidColorBrush(Color.Parse("#CBD5E1"));
    private static readonly IBrush QuoteBorderBrush = new SolidColorBrush(Color.Parse("#38BDF8"));
    private static readonly IBrush CodeCardBg = new SolidColorBrush(Color.Parse("#0D1117"));
    private static readonly IBrush CodeCardBorder = new SolidColorBrush(Color.Parse("#30363D"));
    private static readonly IBrush CodeLangBrush = new SolidColorBrush(Color.Parse("#94A3B8"));
    private static readonly IBrush CodeTextBrush = new SolidColorBrush(Color.Parse("#A5F3FC"));
    private static readonly IBrush InlineCodeBg = new SolidColorBrush(Color.Parse("#1E293B"));
    private static readonly IBrush LinkBrush = new SolidColorBrush(Color.Parse("#38BDF8"));
    private static readonly IBrush LinkBg = new SolidColorBrush(Color.Parse("#0C2438"));
    private static readonly IBrush LinkBorder = new SolidColorBrush(Color.Parse("#0284C7"));
    private static readonly Regex UrlRegex = new(@"https?://[^\s<>""']+", RegexOptions.Compiled);
    private static readonly Regex MdLinkRegex = new(@"\[([^\]]+)\]\((https?://[^\)]+)\)", RegexOptions.Compiled);

    public static void OpenUrlNative(string url)
    {
        string trimmed = url.Trim();
        if (!(trimmed.StartsWith("https://", StringComparison.OrdinalIgnoreCase)
            || trimmed.StartsWith("http://", StringComparison.OrdinalIgnoreCase)))
        {
            return;
        }
        try
        {
            if (OperatingSystem.IsLinux())
            {
                Process.Start(new ProcessStartInfo("xdg-open", trimmed) { UseShellExecute = false });
            }
            else
            {
                Process.Start(new ProcessStartInfo(trimmed) { UseShellExecute = true });
            }
        }
        catch { }
    }

    public static List<(string Label, string Url)> ExtractLinks(string input)
    {
        List<(string Label, string Url)> result = [];
        HashSet<string> seen = new(StringComparer.Ordinal);
        if (string.IsNullOrEmpty(input)) return result;

        foreach (Match m in MdLinkRegex.Matches(input))
        {
            string lbl = m.Groups[1].Value;
            string url = m.Groups[2].Value;
            if (seen.Add(url)) result.Add((lbl, url));
        }
        foreach (Match m in UrlRegex.Matches(input))
        {
            string url = m.Value.TrimEnd('.', ',', ';', ':', '!', '?', ')', ']');
            if (url.Length > 8 && seen.Add(url))
            {
                result.Add((url, url));
            }
        }
        return result;
    }

    private static readonly Regex OrderedListRegex = new(@"^(\d+\.)\s+(.*)$", RegexOptions.Compiled);

    public static List<MdBlock> Parse(string input)
    {
        List<MdBlock> blocks = [];
        if (string.IsNullOrEmpty(input))
        {
            return blocks;
        }

        string[] lines = input.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n');
        int i = 0;
        while (i < lines.Length)
        {
            string line = lines[i];
            string trimmed = line.TrimStart();

            if (trimmed.StartsWith("```", StringComparison.Ordinal))
            {
                string lang = trimmed[3..].Trim();
                StringBuilder code = new();
                i++;
                while (i < lines.Length && !lines[i].TrimStart().StartsWith("```", StringComparison.Ordinal))
                {
                    if (code.Length > 0) code.Append('\n');
                    code.Append(lines[i]);
                    i++;
                }
                if (i < lines.Length) i++; // consume closing ```
                blocks.Add(new MdBlock(MdBlockKind.CodeBlock, code.ToString(), lang));
                continue;
            }

            if (trimmed.StartsWith("> ", StringComparison.Ordinal) || trimmed == ">")
            {
                StringBuilder quote = new();
                while (i < lines.Length)
                {
                    string qt = lines[i].TrimStart();
                    if (qt.StartsWith("> ", StringComparison.Ordinal))
                    {
                        if (quote.Length > 0) quote.Append('\n');
                        quote.Append(qt[2..]);
                        i++;
                    }
                    else if (qt == ">")
                    {
                        if (quote.Length > 0) quote.Append('\n');
                        i++;
                    }
                    else break;
                }
                blocks.Add(new MdBlock(MdBlockKind.Quote, quote.ToString()));
                continue;
            }

            if (trimmed.StartsWith("- ", StringComparison.Ordinal) || trimmed.StartsWith("* ", StringComparison.Ordinal))
            {
                blocks.Add(new MdBlock(MdBlockKind.ListItem, trimmed[2..], "•"));
                i++;
                continue;
            }

            Match ordMatch = OrderedListRegex.Match(trimmed);
            if (ordMatch.Success)
            {
                blocks.Add(new MdBlock(MdBlockKind.ListItem, ordMatch.Groups[2].Value, ordMatch.Groups[1].Value));
                i++;
                continue;
            }

            // Collect contiguous paragraph lines until blank line or block starter.
            StringBuilder para = new();
            while (i < lines.Length)
            {
                string cur = lines[i];
                string ct = cur.TrimStart();
                if (para.Length > 0 && (ct.StartsWith("```", StringComparison.Ordinal)
                    || ct.StartsWith("> ", StringComparison.Ordinal)
                    || ct == ">"
                    || ct.StartsWith("- ", StringComparison.Ordinal)
                    || ct.StartsWith("* ", StringComparison.Ordinal)
                    || OrderedListRegex.IsMatch(ct)))
                {
                    break;
                }
                if (string.IsNullOrEmpty(cur))
                {
                    i++;
                    if (para.Length > 0) break;
                    continue;
                }
                if (para.Length > 0) para.Append('\n');
                para.Append(cur);
                i++;
            }
            if (para.Length > 0)
            {
                blocks.Add(new MdBlock(MdBlockKind.Paragraph, para.ToString()));
            }
        }
        return blocks;
    }

    public static string? ExtractFirstCodeBlock(string input)
    {
        foreach (MdBlock b in Parse(input))
        {
            if (b.Kind == MdBlockKind.CodeBlock) return b.Text;
        }
        return null;
    }

    public static void PopulatePanel(
        StackPanel host,
        string body,
        string copyCodeLabel,
        Action<string> onCopyCode,
        ContextMenu? sharedContextMenu)
    {
        host.Children.Clear();
        List<MdBlock> blocks = Parse(body);
        if (blocks.Count == 0)
        {
            var tb = new SelectableTextBlock
            {
                Text = body,
                TextWrapping = TextWrapping.Wrap,
                FontSize = 14,
                Foreground = TextBrush,
                ContextMenu = sharedContextMenu
            };
            host.Children.Add(tb);
            return;
        }

        // Merge consecutive Paragraph + ListItem blocks into ONE SelectableTextBlock so
        // formatted lists can be drag-selected cleanly as a single continuous selection.
        List<MdBlock> pendingFlow = [];
        void FlushPendingFlow()
        {
            if (pendingFlow.Count == 0) return;
            var tb = new SelectableTextBlock
            {
                TextWrapping = TextWrapping.Wrap,
                FontSize = 14,
                Foreground = TextBrush,
                ContextMenu = sharedContextMenu
            };
            if (tb.Inlines is not null)
            {
                for (int idx = 0; idx < pendingFlow.Count; idx++)
                {
                    if (idx > 0) tb.Inlines.Add(new LineBreak());
                    MdBlock b = pendingFlow[idx];
                    if (b.Kind == MdBlockKind.ListItem)
                    {
                        string bullet = string.IsNullOrEmpty(b.Language) ? "•" : b.Language;
                        tb.Inlines.Add(new Run($"{bullet} ") { Foreground = QuoteBorderBrush });
                    }
                    AppendInlines(tb.Inlines, b.Text, TextBrush);
                }
            }
            host.Children.Add(tb);
            pendingFlow.Clear();
        }

        foreach (MdBlock block in blocks)
        {
            switch (block.Kind)
            {
                case MdBlockKind.CodeBlock:
                {
                    FlushPendingFlow();
                    var headerDock = new DockPanel { Margin = new Thickness(0, 0, 0, 4) };
                    var copyBtn = new Button
                    {
                        Content = copyCodeLabel,
                        FontSize = 10,
                        Padding = new Thickness(6, 2)
                    };
                    string captured = block.Text;
                    copyBtn.Click += (_, _) => onCopyCode(captured);
                    DockPanel.SetDock(copyBtn, Dock.Right);
                    headerDock.Children.Add(copyBtn);

                    headerDock.Children.Add(new TextBlock
                    {
                        Text = string.IsNullOrEmpty(block.Language) ? "code" : block.Language,
                        FontSize = 10,
                        Foreground = CodeLangBrush,
                        VerticalAlignment = VerticalAlignment.Center
                    });

                    var codeText = new SelectableTextBlock
                    {
                        Text = block.Text,
                        FontFamily = MonoFont,
                        FontSize = 12.5,
                        Foreground = CodeTextBrush,
                        TextWrapping = TextWrapping.Wrap,
                        ContextMenu = sharedContextMenu
                    };

                    var inner = new StackPanel { Spacing = 2 };
                    inner.Children.Add(headerDock);
                    inner.Children.Add(codeText);

                    host.Children.Add(new Border
                    {
                        Background = CodeCardBg,
                        BorderBrush = CodeCardBorder,
                        BorderThickness = new Thickness(1),
                        CornerRadius = new CornerRadius(6),
                        Padding = new Thickness(8, 6),
                        Margin = new Thickness(0, 2),
                        Child = inner
                    });
                    break;
                }

                case MdBlockKind.Quote:
                {
                    FlushPendingFlow();
                    var tb = CreateInlineSelectable(block.Text, QuoteTextBrush, sharedContextMenu);
                    host.Children.Add(new Border
                    {
                        BorderBrush = QuoteBorderBrush,
                        BorderThickness = new Thickness(3, 0, 0, 0),
                        Padding = new Thickness(8, 2, 0, 2),
                        Margin = new Thickness(0, 2),
                        Child = tb
                    });
                    break;
                }

                case MdBlockKind.ListItem:
                default:
                {
                    pendingFlow.Add(block);
                    break;
                }
            }
        }
        FlushPendingFlow();

        List<(string Label, string Url)> links = ExtractLinks(body);
        if (links.Count > 0)
        {
            var wrap = new WrapPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 2, 0, 0) };
            foreach ((string lbl, string url) in links)
            {
                string capturedUrl = url;
                var linkBtn = new Button
                {
                    Content = $"↗ {lbl}",
                    FontSize = 11,
                    Padding = new Thickness(7, 2),
                    Margin = new Thickness(0, 2, 6, 2),
                    Background = LinkBg,
                    BorderBrush = LinkBorder,
                    BorderThickness = new Thickness(1),
                    Foreground = LinkBrush,
                    Cursor = new Cursor(StandardCursorType.Hand)
                };
                linkBtn.Click += (_, _) => OpenUrlNative(capturedUrl);
                wrap.Children.Add(linkBtn);
            }
            host.Children.Add(wrap);
        }
    }

    private static SelectableTextBlock CreateInlineSelectable(string text, IBrush defaultBrush, ContextMenu? ctxMenu)
    {
        var tb = new SelectableTextBlock
        {
            TextWrapping = TextWrapping.Wrap,
            FontSize = 14,
            Foreground = defaultBrush,
            ContextMenu = ctxMenu
        };
        if (tb.Inlines is not null)
        {
            AppendInlines(tb.Inlines, text, defaultBrush);
        }
        return tb;
    }

    private static void AppendInlines(InlineCollection inlines, string text, IBrush defaultBrush)
    {
        int i = 0;
        StringBuilder plain = new();

        void FlushPlain()
        {
            if (plain.Length > 0)
            {
                inlines.Add(new Run(plain.ToString()) { Foreground = defaultBrush });
                plain.Clear();
            }
        }

        while (i < text.Length)
        {
            // Inline code `...`
            if (text[i] == '`')
            {
                int close = text.IndexOf('`', i + 1);
                if (close > i + 1)
                {
                    FlushPlain();
                    inlines.Add(new Run(text[(i + 1)..close])
                    {
                        FontFamily = MonoFont,
                        FontSize = 13,
                        Foreground = CodeTextBrush,
                        Background = InlineCodeBg
                    });
                    i = close + 1;
                    continue;
                }
            }

            // Bold **...**
            if (i + 1 < text.Length && text[i] == '*' && text[i + 1] == '*')
            {
                int close = text.IndexOf("**", i + 2, StringComparison.Ordinal);
                if (close > i + 2)
                {
                    FlushPlain();
                    inlines.Add(new Run(text[(i + 2)..close])
                    {
                        FontWeight = FontWeight.Bold,
                        Foreground = defaultBrush
                    });
                    i = close + 2;
                    continue;
                }
            }

            // Strikethrough ~~...~~
            if (i + 1 < text.Length && text[i] == '~' && text[i + 1] == '~')
            {
                int close = text.IndexOf("~~", i + 2, StringComparison.Ordinal);
                if (close > i + 2)
                {
                    FlushPlain();
                    inlines.Add(new Run(text[(i + 2)..close])
                    {
                        TextDecorations = TextDecorations.Strikethrough,
                        Foreground = QuoteLangColor()
                    });
                    i = close + 2;
                    continue;
                }
            }

            // Italic *...*
            if (text[i] == '*')
            {
                int close = text.IndexOf('*', i + 1);
                if (close > i + 1)
                {
                    FlushPlain();
                    inlines.Add(new Run(text[(i + 1)..close])
                    {
                        FontStyle = FontStyle.Italic,
                        Foreground = defaultBrush
                    });
                    i = close + 1;
                    continue;
                }
            }

            plain.Append(text[i]);
            i++;
        }

        FlushPlain();
    }

    private static IBrush QuoteLangColor() => CodeLangBrush;
}

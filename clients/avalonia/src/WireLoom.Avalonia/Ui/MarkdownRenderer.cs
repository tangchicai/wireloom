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
    Heading,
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
    // Standard Fixed GitHub Dark / One Dark Markdown Palette (never tinted by user accent)
    private static readonly IBrush TextBrush = new SolidColorBrush(Color.Parse("#FFFFFF"));
    private static readonly IBrush QuoteTextBrush = new SolidColorBrush(Color.Parse("#A1A6B3"));
    private static readonly IBrush QuoteBorderBrush = new SolidColorBrush(Color.Parse("#4B5263"));
    private static readonly IBrush QuoteBgBrush = new SolidColorBrush(Color.Parse("#141519"));
    private static readonly IBrush CodeCardBg = new SolidColorBrush(Color.Parse("#111216"));
    private static readonly IBrush CodeCardBorder = new SolidColorBrush(Color.Parse("#262830"));
    private static readonly IBrush CodeLangBrush = new SolidColorBrush(Color.Parse("#8B949E"));
    private static readonly IBrush CodeTextBrush = new SolidColorBrush(Color.Parse("#E6EDF3"));
    private static readonly IBrush InlineCodeBg = new SolidColorBrush(Color.Parse("#111216"));
    private static readonly IBrush LinkBrush = new SolidColorBrush(Color.Parse("#58A6FF"));
    private static readonly IBrush LinkBg = new SolidColorBrush(Color.Parse("#141A24"));
    private static readonly IBrush LinkBorder = new SolidColorBrush(Color.Parse("#262830"));
    private static readonly IBrush SynKeywordBrush = new SolidColorBrush(Color.Parse("#FF7B72"));
    private static readonly IBrush SynStringBrush = new SolidColorBrush(Color.Parse("#A5D6FF"));
    private static readonly IBrush SynNumberBrush = new SolidColorBrush(Color.Parse("#79C0FF"));
    private static readonly IBrush SynCommentBrush = new SolidColorBrush(Color.Parse("#8B949E"));
    private static readonly IBrush SynTypeBrush = new SolidColorBrush(Color.Parse("#FFA657"));
    private static readonly IBrush SynFunctionBrush = new SolidColorBrush(Color.Parse("#D2A8FF"));
    private static readonly Regex UrlRegex = new(@"https?://[^\s<>""']+", RegexOptions.Compiled);
    private static readonly Regex MdLinkRegex = new(@"\[([^\]]+)\]\((https?://[^\)]+)\)", RegexOptions.Compiled);
    private static readonly Regex HeadingRegex = new(@"^(#{1,6})\s+(.*)$", RegexOptions.Compiled);

    private static readonly HashSet<string> CodeKeywords = new(StringComparer.Ordinal)
    {
        "fn","let","mut","const","static","pub","struct","enum","impl","trait","type","where","use","mod",
        "crate","super","self","Self","async","await","move","match","if","else","for","while","loop","in",
        "break","continue","return","unsafe","as","true","false","null","nil","None","Some","Ok","Err",
        "function","var","class","interface","import","export","from","default","new","this","try","catch",
        "throw","switch","case","void","def","elif","lambda","pass","with","not","and","or","is","True","False",
        "public","private","protected","internal","override","readonly","namespace","using","record","partial",
        "package","func","defer","go","auto","constexpr","nullptr","SELECT","FROM","WHERE","INSERT","UPDATE",
        "DELETE","CREATE","TABLE","JOIN","ORDER","GROUP","LIMIT"
    };

    private static readonly HashSet<string> CodePrimitiveTypes = new(StringComparer.Ordinal)
    {
        "bool","char","str","i8","i16","i32","i64","isize","u8","u16","u32","u64","usize","f32","f64",
        "int","uint","float","double","long","byte","string","object","decimal","size_t"
    };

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

            Match headMatch = HeadingRegex.Match(trimmed);
            if (headMatch.Success)
            {
                blocks.Add(new MdBlock(MdBlockKind.Heading, headMatch.Groups[2].Value, headMatch.Groups[1].Value.Length.ToString()));
                i++;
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
                case MdBlockKind.Heading:
                {
                    FlushPendingFlow();
                    int lvl = int.TryParse(block.Language, out int parsedLvl) ? parsedLvl : 1;
                    double fsz = lvl == 1 ? 17 : (lvl == 2 ? 15.5 : 14.5);
                    var tb = new SelectableTextBlock
                    {
                        TextWrapping = TextWrapping.Wrap,
                        FontSize = fsz,
                        FontWeight = FontWeight.Bold,
                        Foreground = TextBrush,
                        Margin = new Thickness(0, 2),
                        ContextMenu = sharedContextMenu
                    };
                    if (tb.Inlines is not null) AppendInlines(tb.Inlines, block.Text, TextBrush);
                    host.Children.Add(tb);
                    break;
                }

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
                        FontFamily = MonoFont,
                        FontSize = 12.5,
                        Foreground = CodeTextBrush,
                        TextWrapping = TextWrapping.Wrap,
                        ContextMenu = sharedContextMenu
                    };
                    if (codeText.Inlines is not null)
                    {
                        AppendHighlightedCodeInlines(codeText.Inlines, block.Language, block.Text);
                    }

                    var inner = new StackPanel { Spacing = 2 };
                    inner.Children.Add(headerDock);
                    inner.Children.Add(codeText);

                    host.Children.Add(new Border
                    {
                        Background = CodeCardBg,
                        BorderBrush = CodeCardBorder,
                        BorderThickness = new Thickness(1),
                        CornerRadius = new CornerRadius(7),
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
                        Background = QuoteBgBrush,
                        BorderBrush = QuoteBorderBrush,
                        BorderThickness = new Thickness(3, 0, 0, 0),
                        CornerRadius = new CornerRadius(4),
                        Padding = new Thickness(8, 3, 8, 3),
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

    private static void AppendHighlightedCodeInlines(InlineCollection inlines, string lang, string code)
    {
        string ll = (lang ?? string.Empty).Trim().ToLowerInvariant();
        bool hashComments = ll is "" or "py" or "python" or "sh" or "bash" or "zsh" or "toml" or "yaml" or "yml" or "ps1" or "pwsh" or "cmake";
        bool dashComments = ll is "sql" or "lua";

        int n = code.Length;
        int i = 0;
        StringBuilder plain = new();
        void FlushPlain()
        {
            if (plain.Length > 0)
            {
                inlines.Add(new Run(plain.ToString()) { Foreground = CodeTextBrush });
                plain.Clear();
            }
        }

        while (i < n)
        {
            char c = code[i];
            if (c == '/' && i + 1 < n && code[i + 1] == '/')
            {
                FlushPlain();
                int s = i;
                while (i < n && code[i] != '\n') i++;
                inlines.Add(new Run(code[s..i]) { Foreground = SynCommentBrush });
                continue;
            }
            if (c == '/' && i + 1 < n && code[i + 1] == '*')
            {
                FlushPlain();
                int s = i;
                i += 2;
                while (i + 1 < n && !(code[i] == '*' && code[i + 1] == '/')) i++;
                i = Math.Min(n, i + 2);
                inlines.Add(new Run(code[s..i]) { Foreground = SynCommentBrush });
                continue;
            }
            if (hashComments && c == '#' && !(i + 1 < n && code[i + 1] == '['))
            {
                FlushPlain();
                int s = i;
                while (i < n && code[i] != '\n') i++;
                inlines.Add(new Run(code[s..i]) { Foreground = SynCommentBrush });
                continue;
            }
            if (dashComments && c == '-' && i + 1 < n && code[i + 1] == '-')
            {
                FlushPlain();
                int s = i;
                while (i < n && code[i] != '\n') i++;
                inlines.Add(new Run(code[s..i]) { Foreground = SynCommentBrush });
                continue;
            }
            if (c is '"' or '\'' or '`')
            {
                FlushPlain();
                char q = c;
                int s = i++;
                while (i < n)
                {
                    if (code[i] == '\\' && i + 1 < n) { i += 2; continue; }
                    if (code[i] == q) { i++; break; }
                    if (code[i] == '\n' && q != '`') break;
                    i++;
                }
                inlines.Add(new Run(code[s..i]) { Foreground = SynStringBrush });
                continue;
            }
            if (char.IsAsciiDigit(c) && (i == 0 || !(char.IsLetterOrDigit(code[i - 1]) || code[i - 1] == '_')))
            {
                FlushPlain();
                int s = i++;
                while (i < n && (char.IsLetterOrDigit(code[i]) || code[i] == '_'
                       || (code[i] == '.' && i + 1 < n && char.IsAsciiDigit(code[i + 1])))) i++;
                inlines.Add(new Run(code[s..i]) { Foreground = SynNumberBrush });
                continue;
            }
            if (char.IsLetter(c) || c == '_')
            {
                int s = i++;
                while (i < n && (char.IsLetterOrDigit(code[i]) || code[i] == '_')) i++;
                string word = code[s..i];
                int k = i;
                while (k < n && (code[k] == ' ' || code[k] == '\t')) k++;
                bool isFunc = k < n && (code[k] == '(' || code[k] == '!');
                bool isPascal = word.Length >= 2 && char.IsUpper(word[0]) && word.AsSpan(1).IndexOfAnyInRange('a', 'z') >= 0;
                if (CodeKeywords.Contains(word))
                {
                    FlushPlain();
                    inlines.Add(new Run(word) { Foreground = SynKeywordBrush });
                }
                else if (CodePrimitiveTypes.Contains(word) || isPascal)
                {
                    FlushPlain();
                    inlines.Add(new Run(word) { Foreground = SynTypeBrush });
                }
                else if (isFunc)
                {
                    FlushPlain();
                    inlines.Add(new Run(word) { Foreground = SynFunctionBrush });
                }
                else
                {
                    plain.Append(word);
                }
                continue;
            }
            plain.Append(c);
            i++;
        }
        FlushPlain();
    }
}

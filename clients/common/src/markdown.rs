/// Lightweight, allocation-conscious Markdown parser supporting multiline messages,
/// fenced code blocks (` ```lang ... ``` `), blockquotes (`> `), bullet/ordered lists,
/// inline code (`` `...` ``), **bold**, *italic*, ~~strikethrough~~, and links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Paragraph(Vec<MdSpan>),
    CodeBlock { lang: String, code: String },
    Quote(Vec<MdSpan>),
    ListItem { bullet: String, spans: Vec<MdSpan> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Strike(String),
    Code(String),
    Link { label: String, url: String },
    LineBreak,
}

pub fn parse_markdown(input: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut lines = input.lines().peekable();
    let mut para_lines: Vec<&str> = Vec::new();

    let flush_para = |para_lines: &mut Vec<&str>, blocks: &mut Vec<MdBlock>| {
        if para_lines.is_empty() {
            return;
        }
        let mut spans = Vec::new();
        for (i, line) in para_lines.drain(..).enumerate() {
            if i > 0 {
                spans.push(MdSpan::LineBreak);
            }
            parse_inline_into(line, &mut spans);
        }
        blocks.push(MdBlock::Paragraph(spans));
    };

    while let Some(line) = lines.next() {
        let trimmed_start = line.trim_start();
        if let Some(fence_rest) = trimmed_start.strip_prefix("```") {
            flush_para(&mut para_lines, &mut blocks);
            let lang = fence_rest.trim().to_string();
            let mut code = String::new();
            let mut first = true;
            for next_line in lines.by_ref() {
                if next_line.trim_start().starts_with("```") {
                    break;
                }
                if !first {
                    code.push('\n');
                }
                first = false;
                code.push_str(next_line);
            }
            blocks.push(MdBlock::CodeBlock { lang, code });
            continue;
        }

        if line.trim().is_empty() {
            flush_para(&mut para_lines, &mut blocks);
            continue;
        }

        if let Some(q) = trimmed_start.strip_prefix("> ") {
            flush_para(&mut para_lines, &mut blocks);
            let mut spans = Vec::new();
            parse_inline_into(q, &mut spans);
            blocks.push(MdBlock::Quote(spans));
            continue;
        }

        if let Some(item) = trimmed_start
            .strip_prefix("- ")
            .or_else(|| trimmed_start.strip_prefix("* "))
        {
            flush_para(&mut para_lines, &mut blocks);
            let mut spans = Vec::new();
            parse_inline_into(item, &mut spans);
            blocks.push(MdBlock::ListItem {
                bullet: "•".to_string(),
                spans,
            });
            continue;
        }

        if let Some((num, rest)) = parse_ordered_list_prefix(trimmed_start) {
            flush_para(&mut para_lines, &mut blocks);
            let mut spans = Vec::new();
            parse_inline_into(rest, &mut spans);
            blocks.push(MdBlock::ListItem {
                bullet: format!("{num}."),
                spans,
            });
            continue;
        }

        para_lines.push(line);
    }

    flush_para(&mut para_lines, &mut blocks);
    if blocks.is_empty() && !input.is_empty() {
        blocks.push(MdBlock::Paragraph(vec![MdSpan::Text(input.to_string())]));
    }
    blocks
}

fn parse_ordered_list_prefix(s: &str) -> Option<(&str, &str)> {
    let dot = s.find(". ")?;
    if dot == 0 || dot > 4 {
        return None;
    }
    let num = &s[..dot];
    if num.bytes().all(|b| b.is_ascii_digit()) {
        Some((num, &s[dot + 2..]))
    } else {
        None
    }
}

fn parse_inline_into(line: &str, out: &mut Vec<MdSpan>) {
    let mut rest = line;
    let mut text_acc = String::new();

    let flush_text = |acc: &mut String, out: &mut Vec<MdSpan>| {
        if !acc.is_empty() {
            out.push(MdSpan::Text(std::mem::take(acc)));
        }
    };

    while !rest.is_empty() {
        // Inline code: `...`
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            flush_text(&mut text_acc, out);
            out.push(MdSpan::Code(after[..end].to_string()));
            rest = &after[end + 1..];
            continue;
        }
        // Bold: **...**
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            flush_text(&mut text_acc, out);
            out.push(MdSpan::Bold(after[..end].to_string()));
            rest = &after[end + 2..];
            continue;
        }
        // Strikethrough: ~~...~~
        if let Some(after) = rest.strip_prefix("~~")
            && let Some(end) = after.find("~~")
            && end > 0
        {
            flush_text(&mut text_acc, out);
            out.push(MdSpan::Strike(after[..end].to_string()));
            rest = &after[end + 2..];
            continue;
        }
        // Italic: *...*
        if let Some(after) = rest.strip_prefix('*')
            && !after.starts_with('*')
            && let Some(end) = after.find('*')
            && end > 0
        {
            flush_text(&mut text_acc, out);
            out.push(MdSpan::Italic(after[..end].to_string()));
            rest = &after[end + 1..];
            continue;
        }
        // Markdown link: [label](url)
        if let Some(after_open) = rest.strip_prefix('[')
            && let Some(close_bracket) = after_open.find("](")
            && let Some(close_paren) = after_open[close_bracket + 2..].find(')')
        {
            let label = &after_open[..close_bracket];
            let url = &after_open[close_bracket + 2..close_bracket + 2 + close_paren];
            if !label.is_empty() && !url.is_empty() {
                flush_text(&mut text_acc, out);
                out.push(MdSpan::Link {
                    label: label.to_string(),
                    url: url.to_string(),
                });
                rest = &after_open[close_bracket + 2 + close_paren + 1..];
                continue;
            }
        }
        // Bare HTTP/HTTPS URL auto-link
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let end_ws = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .unwrap_or(rest.len());
            let mut candidate = &rest[..end_ws];
            while let Some(last) = candidate.chars().last() {
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?')
                    || (last == ')' && candidate.matches(')').count() > candidate.matches('(').count())
                    || (last == ']' && candidate.matches(']').count() > candidate.matches('[').count())
                {
                    candidate = &candidate[..candidate.len() - last.len_utf8()];
                } else {
                    break;
                }
            }
            if candidate.len() > "http://a".len() {
                flush_text(&mut text_acc, out);
                out.push(MdSpan::Link {
                    label: candidate.to_string(),
                    url: candidate.to_string(),
                });
                rest = &rest[candidate.len()..];
                continue;
            }
        }
        let ch = rest.chars().next().expect("non-empty");
        text_acc.push(ch);
        rest = &rest[ch.len_utf8()..];
    }

    flush_text(&mut text_acc, out);
}

pub fn spans_to_plain(spans: &[MdSpan]) -> String {
    let mut s = String::new();
    for sp in spans {
        match sp {
            MdSpan::Text(t) | MdSpan::Bold(t) | MdSpan::Italic(t) | MdSpan::Strike(t) => {
                s.push_str(t)
            }
            MdSpan::Code(c) => {
                s.push('`');
                s.push_str(c);
                s.push('`');
            }
            MdSpan::Link { label, url } => {
                s.push_str(label);
                if label != url {
                    s.push_str(" (");
                    s.push_str(url);
                    s.push(')');
                }
            }
            MdSpan::LineBreak => s.push('\n'),
        }
    }
    s
}

pub fn escape_pango(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Converts parsed inline Markdown spans into GTK4 Pango markup (safe, escaped, selectable).
pub fn spans_to_pango(spans: &[MdSpan]) -> String {
    let mut out = String::new();
    for sp in spans {
        match sp {
            MdSpan::Text(t) => out.push_str(&escape_pango(t)),
            MdSpan::Bold(t) => {
                out.push_str("<b>");
                out.push_str(&escape_pango(t));
                out.push_str("</b>");
            }
            MdSpan::Italic(t) => {
                out.push_str("<i>");
                out.push_str(&escape_pango(t));
                out.push_str("</i>");
            }
            MdSpan::Strike(t) => {
                out.push_str("<s>");
                out.push_str(&escape_pango(t));
                out.push_str("</s>");
            }
            MdSpan::Code(c) => {
                out.push_str("<span font_family=\"monospace\" background=\"#1e293b\" foreground=\"#7dd3fc\"> ");
                out.push_str(&escape_pango(c));
                out.push_str(" </span>");
            }
            MdSpan::Link { label, url } => {
                out.push_str("<a href=\"");
                out.push_str(&escape_pango(url));
                out.push_str("\"><span foreground=\"#38bdf8\" underline=\"single\">");
                out.push_str(&escape_pango(label));
                out.push_str("</span></a>");
            }
            MdSpan::LineBreak => out.push('\n'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiline_codeblock_and_inline_markdown() {
        let md = "Hello **world** with `inline_code`\nsecond line\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n- item *one*";
        let blocks = parse_markdown(md);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0], MdBlock::Paragraph(_)));
        assert_eq!(
            blocks[1],
            MdBlock::CodeBlock {
                lang: "rust".into(),
                code: "fn main() {\n    println!(\"hi\");\n}".into()
            }
        );
        assert!(matches!(blocks[2], MdBlock::ListItem { .. }));
    }

    #[test]
    fn autolinks_bare_urls_and_strips_trailing_punctuation() {
        let blocks = parse_markdown("See https://github.com/tangchicai/wireloom, and (https://example.com/a?b=1).");
        assert_eq!(blocks.len(), 1);
        let MdBlock::Paragraph(spans) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let links: Vec<&str> = spans
            .iter()
            .filter_map(|s| match s {
                MdSpan::Link { url, .. } => Some(url.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            links,
            vec![
                "https://github.com/tangchicai/wireloom",
                "https://example.com/a?b=1"
            ]
        );
    }
}

use crate::theme::{
    MD_INLINE_CODE_BG, MD_INLINE_CODE_FG, MD_LINK_FG, MD_SYN_COMMENT, MD_SYN_FUNCTION,
    MD_SYN_KEYWORD, MD_SYN_NUMBER, MD_SYN_PLAIN, MD_SYN_STRING, MD_SYN_TYPE, ThemeTokens,
};

/// Lightweight, allocation-conscious Markdown parser supporting multiline messages,
/// headings (`# .. ###`), fenced code blocks (` ```lang ... ``` `) with zero-dependency
/// syntax highlighting, blockquotes (`> `), bullet/ordered lists, inline code (`` `...` ``),
/// **bold**, *italic*, ~~strikethrough~~, and links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, spans: Vec<MdSpan> },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeTokenKind {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
    Type,
    Function,
}

impl CodeTokenKind {
    /// Returns the fixed GitHub Dark / One Dark color for this syntax token (never tinted by app accent).
    pub const fn rgb(self) -> u32 {
        match self {
            Self::Plain => MD_SYN_PLAIN,
            Self::Keyword => MD_SYN_KEYWORD,
            Self::String => MD_SYN_STRING,
            Self::Number => MD_SYN_NUMBER,
            Self::Comment => MD_SYN_COMMENT,
            Self::Type => MD_SYN_TYPE,
            Self::Function => MD_SYN_FUNCTION,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeToken {
    pub kind: CodeTokenKind,
    pub text: String,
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

        if let Some((level, rest)) = parse_heading_prefix(trimmed_start) {
            flush_para(&mut para_lines, &mut blocks);
            let mut spans = Vec::new();
            parse_inline_into(rest, &mut spans);
            blocks.push(MdBlock::Heading { level, spans });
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

fn parse_heading_prefix(s: &str) -> Option<(u8, &str)> {
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && s.as_bytes().get(hashes) == Some(&b' ') {
        Some((hashes as u8, s[hashes + 1..].trim()))
    } else {
        None
    }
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

/// Lightweight zero-dependency code tokenizer (GitHub Dark / One Dark palette)
/// covering Rust, C/C++, C#, JS/TS, Python, Go, Shell, JSON, SQL, TOML, YAML, and generic code.
pub fn tokenize_code(lang: &str, code: &str) -> Vec<CodeToken> {
    let lang_l = lang.trim().to_ascii_lowercase();
    let hash_comments = matches!(
        lang_l.as_str(),
        "py" | "python" | "sh" | "bash" | "zsh" | "shell" | "toml" | "yaml" | "yml" | "rb" | "ruby" | "perl" | "r" | "ps1" | "pwsh" | "cmake" | "makefile" | ""
    );
    let dash_comments = matches!(lang_l.as_str(), "sql" | "lua" | "haskell" | "hs");
    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens: Vec<CodeToken> = Vec::new();

    let push_tok = |tokens: &mut Vec<CodeToken>, kind: CodeTokenKind, slice: &str| {
        if slice.is_empty() {
            return;
        }
        if let Some(last) = tokens.last_mut()
            && last.kind == kind
        {
            last.text.push_str(slice);
            return;
        }
        tokens.push(CodeToken {
            kind,
            text: slice.to_string(),
        });
    };

    while i < len {
        let b = bytes[i];

        // Line comment: //
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            push_tok(&mut tokens, CodeTokenKind::Comment, &code[start..i]);
            continue;
        }
        // Block comment: /* ... */
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            push_tok(&mut tokens, CodeTokenKind::Comment, &code[start..i]);
            continue;
        }
        // Hash comment (# ...), skipping Rust #[attr] / C #include
        if hash_comments && b == b'#' && !(i + 1 < len && bytes[i + 1] == b'[') {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            push_tok(&mut tokens, CodeTokenKind::Comment, &code[start..i]);
            continue;
        }
        // SQL/Lua -- comment
        if dash_comments && b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            push_tok(&mut tokens, CodeTokenKind::Comment, &code[start..i]);
            continue;
        }

        // Strings: "...", '...', `...`
        if b == b'"' || b == b'\'' || b == b'`' {
            // Avoid mistaking Rust lifetime `'a` for a char literal
            if b == b'\'' && matches!(lang_l.as_str(), "rs" | "rust") {
                let mut is_char = false;
                if i + 2 < len && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                    is_char = true;
                } else if i + 3 < len && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'' {
                    is_char = true;
                }
                if !is_char {
                    push_tok(&mut tokens, CodeTokenKind::Plain, "'");
                    i += 1;
                    continue;
                }
            }
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                if bytes[i] == b'\n' && quote != b'`' {
                    break;
                }
                i += 1;
            }
            push_tok(&mut tokens, CodeTokenKind::String, &code[start..i]);
            continue;
        }

        // Numbers: 0x..., 123, 3.14
        if b.is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || (bytes[i] == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit()))
            {
                i += 1;
            }
            push_tok(&mut tokens, CodeTokenKind::Number, &code[start..i]);
            continue;
        }

        // Identifiers / Keywords / Types / Functions
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &code[start..i];
            let next_non_ws = bytes[i..].iter().find(|&&c| c != b' ' && c != b'\t').copied();
            let kind = if is_code_keyword(word) {
                CodeTokenKind::Keyword
            } else if is_code_type(word) {
                CodeTokenKind::Type
            } else if next_non_ws == Some(b'(') || next_non_ws == Some(b'!') {
                CodeTokenKind::Function
            } else {
                CodeTokenKind::Plain
            };
            push_tok(&mut tokens, kind, word);
            continue;
        }

        // Any other UTF-8 char
        let ch = code[i..].chars().next().expect("non-empty");
        let clen = ch.len_utf8();
        push_tok(&mut tokens, CodeTokenKind::Plain, &code[i..i + clen]);
        i += clen;
    }

    tokens
}

fn is_code_keyword(w: &str) -> bool {
    matches!(
        w,
        "fn" | "let" | "mut" | "const" | "static" | "pub" | "struct" | "enum" | "impl" | "trait"
            | "type" | "where" | "use" | "mod" | "crate" | "super" | "self" | "Self" | "async"
            | "await" | "move" | "ref" | "match" | "if" | "else" | "for" | "while" | "loop"
            | "in" | "break" | "continue" | "return" | "unsafe" | "extern" | "as" | "dyn"
            | "true" | "false" | "null" | "nil" | "None" | "Some" | "Ok" | "Err"
            | "function" | "var" | "class" | "interface" | "extends" | "implements" | "import"
            | "export" | "from" | "default" | "new" | "this" | "try" | "catch" | "finally"
            | "throw" | "switch" | "case" | "void" | "typeof" | "instanceof"
            | "def" | "elif" | "lambda" | "pass" | "yield" | "with" | "not" | "and" | "or"
            | "is" | "True" | "False" | "raise" | "global" | "nonlocal"
            | "public" | "private" | "protected" | "internal" | "virtual" | "override"
            | "sealed" | "readonly" | "namespace" | "using" | "record" | "partial" | "get" | "set"
            | "package" | "func" | "defer" | "go" | "chan" | "select" | "range" | "map"
            | "auto" | "template" | "typename" | "constexpr" | "noexcept" | "nullptr" | "sizeof"
            | "SELECT" | "FROM" | "WHERE" | "INSERT" | "INTO" | "UPDATE" | "DELETE" | "CREATE"
            | "TABLE" | "JOIN" | "LEFT" | "RIGHT" | "INNER" | "ON" | "GROUP" | "ORDER" | "BY"
            | "LIMIT" | "VALUES" | "SET" | "AND" | "OR" | "NOT" | "NULL" | "PRIMARY" | "KEY"
            | "echo" | "fi" | "then" | "done" | "esac" | "local"
    )
}

fn is_code_type(w: &str) -> bool {
    if matches!(
        w,
        "bool" | "char" | "str" | "i8" | "i16" | "i32" | "i64" | "i128" | "isize"
            | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "f32" | "f64"
            | "int" | "uint" | "float" | "double" | "long" | "short" | "byte" | "string"
            | "object" | "decimal" | "size_t" | "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t"
            | "int32_t" | "int64_t" | "number" | "boolean" | "any" | "unknown" | "never"
    ) {
        return true;
    }
    let bytes = w.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_uppercase()
        && bytes[1..].iter().any(|b| b.is_ascii_lowercase())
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

/// Converts parsed inline Markdown spans into GTK4 Pango markup using standard GitHub Dark / One Dark colors.
pub fn spans_to_pango(spans: &[MdSpan]) -> String {
    let code_bg = ThemeTokens::css_hex(MD_INLINE_CODE_BG);
    let code_fg = ThemeTokens::css_hex(MD_INLINE_CODE_FG);
    let link_fg = ThemeTokens::css_hex(MD_LINK_FG);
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
                out.push_str("<span font_family=\"monospace\" background=\"");
                out.push_str(&code_bg);
                out.push_str("\" foreground=\"");
                out.push_str(&code_fg);
                out.push_str("\"> ");
                out.push_str(&escape_pango(c));
                out.push_str(" </span>");
            }
            MdSpan::Link { label, url } => {
                out.push_str("<a href=\"");
                out.push_str(&escape_pango(url));
                out.push_str("\"><span foreground=\"");
                out.push_str(&link_fg);
                out.push_str("\" underline=\"single\">");
                out.push_str(&escape_pango(label));
                out.push_str("</span></a>");
            }
            MdSpan::LineBreak => out.push('\n'),
        }
    }
    out
}

/// Converts a fenced code block into syntax-highlighted Pango markup (standard GitHub Dark / One Dark colors).
pub fn code_to_pango(lang: &str, code: &str) -> String {
    let tokens = tokenize_code(lang, code);
    let mut out = String::with_capacity(code.len() * 2);
    for tok in tokens {
        let hex = ThemeTokens::css_hex(tok.kind.rgb());
        out.push_str("<span foreground=\"");
        out.push_str(&hex);
        out.push_str("\">");
        out.push_str(&escape_pango(&tok.text));
        out.push_str("</span>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiline_codeblock_heading_and_inline_markdown() {
        let md = "# Title\nHello **world** with `inline_code`\nsecond line\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n- item *one*";
        let blocks = parse_markdown(md);
        assert_eq!(blocks.len(), 4);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MdBlock::Paragraph(_)));
        assert_eq!(
            blocks[2],
            MdBlock::CodeBlock {
                lang: "rust".into(),
                code: "fn main() {\n    println!(\"hi\");\n}".into()
            }
        );
        assert!(matches!(blocks[3], MdBlock::ListItem { .. }));
    }

    #[test]
    fn tokenizes_rust_code_into_standard_syntax_kinds() {
        let toks = tokenize_code("rust", "fn add(x: i32) -> String { /* ok */ \"hi\" + 42 }");
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::Keyword && t.text == "fn"));
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::Function && t.text == "add"));
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::Type && t.text == "i32"));
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::Type && t.text == "String"));
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::Comment));
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::String && t.text == "\"hi\""));
        assert!(toks.iter().any(|t| t.kind == CodeTokenKind::Number && t.text == "42"));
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

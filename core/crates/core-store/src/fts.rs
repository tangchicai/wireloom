/// CJK-aware tokenizer for SQLite FTS5.
/// Emits lowercased ASCII alphanumeric words plus CJK unigrams and bigrams so that
/// 1-char, 2-char (e.g. "投屏", "语音"), multi-char Chinese, and mixed CJK/ASCII queries
/// match accurately without requiring external ICU extensions.
pub fn tokenize_for_fts(text: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_run: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            out.push(std::mem::take(buf));
        }
    };
    let flush_cjk = |run: &mut Vec<char>, out: &mut Vec<String>| {
        if run.is_empty() {
            return;
        }
        // Emit unigrams
        for &ch in run.iter() {
            out.push(ch.to_string());
        }
        // Emit adjacent bigrams for precise multi-character Chinese matching
        for win in run.windows(2) {
            let mut s = String::with_capacity(8);
            s.push(win[0]);
            s.push(win[1]);
            out.push(s);
        }
        run.clear();
    };

    for ch in text.chars() {
        if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut tokens);
            cjk_run.push(ch);
        } else if ch.is_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut tokens);
            for lc in ch.to_lowercase() {
                ascii_buf.push(lc);
            }
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_run, &mut tokens);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_run, &mut tokens);

    tokens.join(" ")
}

/// Builds a safe FTS5 `MATCH` query expression from arbitrary user input.
/// For CJK runs >= 2 chars, matches bigrams (precise adjacency); for single CJK chars, matches unigram.
pub fn build_fts_match_query(raw_query: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_run: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            out.push(std::mem::take(buf));
        }
    };
    let flush_cjk = |run: &mut Vec<char>, out: &mut Vec<String>| {
        if run.len() == 1 {
            out.push(run[0].to_string());
        } else if run.len() >= 2 {
            for win in run.windows(2) {
                let mut s = String::with_capacity(8);
                s.push(win[0]);
                s.push(win[1]);
                out.push(s);
            }
        }
        run.clear();
    };

    for ch in raw_query.chars() {
        if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut terms);
            cjk_run.push(ch);
        } else if ch.is_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut terms);
            for lc in ch.to_lowercase() {
                ascii_buf.push(lc);
            }
        } else {
            flush_ascii(&mut ascii_buf, &mut terms);
            flush_cjk(&mut cjk_run, &mut terms);
        }
    }
    flush_ascii(&mut ascii_buf, &mut terms);
    flush_cjk(&mut cjk_run, &mut terms);

    if terms.is_empty() {
        return None;
    }

    let quoted: Vec<String> = terms
        .into_iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    Some(quoted.join(" AND "))
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
            | 0x20000..=0x2A6DF
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_cjk_and_mixed_queries() {
        let idx = tokenize_for_fts("今晚测试50Mbps超高清投屏");
        assert!(idx.contains("50mbps"));
        assert!(idx.contains("投屏"));
        assert!(idx.contains("超高"));
        assert!(idx.contains("高清"));

        let q = build_fts_match_query("50Mbps 投屏").unwrap();
        assert_eq!(q, "\"50mbps\" AND \"投屏\"");

        let q_single = build_fts_match_query("屏").unwrap();
        assert_eq!(q_single, "\"屏\"");
    }
}

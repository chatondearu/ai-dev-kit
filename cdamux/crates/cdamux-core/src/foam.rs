//! Find a `foam/...` path in a line of text (pane capture).

/// Trim quotes / trailing punctuation from a path-like token.
/// Does not strip `.` inside extensions (`.md`); only a lone trailing period.
fn trim_path_token(raw: &str) -> &str {
    let s = raw.trim().trim_start_matches(|c: char| {
        matches!(c, '`' | '"' | '\'' | '(' | '[' | '{' | '<')
    });
    let s = s.trim_end_matches(|c: char| {
        matches!(
            c,
            '`' | '"' | '\'' | ')' | ']' | '}' | '>' | ',' | ';' | ':' | '!'
        )
    });
    s.strip_suffix('.').filter(|t| t.contains('/')).unwrap_or(s)
}

fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '~')
}

/// Last `foam/...` (or `…/foam/...`) path-like token in `text`, if any.
///
/// The token comes from pane output: confine it to a known project before opening it.
pub fn extract_foam_path_from_text(text: &str) -> Option<String> {
    let mut last: Option<String> = None;
    let mut i = 0usize;
    while i < text.len() {
        let rest = &text[i..];
        let Some(rel) = rest.find("foam/") else {
            break;
        };
        let abs_at = i + rel;
        // Walk back over absolute / relative path prefix before foam/.
        let mut start = abs_at;
        while start > 0 {
            let Some((prev_idx, prev)) = text[..start].char_indices().next_back() else {
                break;
            };
            if is_path_char(prev) || prev == ':' {
                start = prev_idx;
            } else {
                break;
            }
        }
        let mut end = abs_at + "foam/".len();
        while end < text.len() {
            let ch = text[end..].chars().next().unwrap();
            if is_path_char(ch) {
                end += ch.len_utf8();
            } else {
                break;
            }
        }
        let token = trim_path_token(&text[start..end]);
        if token.contains("foam/") && !token.ends_with("foam/") {
            last = Some(token.to_string());
        }
        i = abs_at + "foam/".len();
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_prefers_last_foam_token() {
        let text = "see foam/index.md then foam/decisions/ADR-004.md.";
        assert_eq!(
            extract_foam_path_from_text(text).as_deref(),
            Some("foam/decisions/ADR-004.md")
        );
        assert_eq!(extract_foam_path_from_text("no foam here"), None);
        assert_eq!(
            extract_foam_path_from_text("touch `foam/a.md` please").as_deref(),
            Some("foam/a.md")
        );
    }
}

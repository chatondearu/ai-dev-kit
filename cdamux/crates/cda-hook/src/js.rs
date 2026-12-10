//! The bits of JavaScript semantics the guards were specified with (they were node
//! scripts): whitespace, `\b`, `split(/x+/)`, `path.resolve`, `fs.realpathSync` and the
//! way a hook payload value reads. No regex crate: PRD-533 keeps this binary to
//! std + serde_json.

use serde_json::Value;
use std::io::Read;

/// `\s` / `String.prototype.trim`: ECMAScript white space and line terminators.
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    ) || is_line_end(c)
}

/// What `.` does not match.
pub fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `\w`.
pub fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.split(/[sep]+/)`: runs of separators split once; a leading or trailing run leaves
/// an empty string at that end.
pub fn split_runs(s: &str, sep: impl Fn(char) -> bool) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut in_sep) = (0, false);
    for (i, c) in s.char_indices() {
        if sep(c) {
            if !in_sep {
                out.push(&s[start..i]);
                in_sep = true;
            }
        } else if in_sep {
            start = i;
            in_sep = false;
        }
    }
    out.push(if in_sep { "" } else { &s[start..] });
    out
}

/// `\b` at byte offset `i` of `s`.
pub fn boundary(s: &str, i: usize) -> bool {
    let word = |b: Option<&u8>| b.is_some_and(|b| is_word(*b as char));
    let b = s.as_bytes();
    word(i.checked_sub(1).and_then(|j| b.get(j))) != word(b.get(i))
}

/// Byte offsets where `needle` occurs in `s`, overlapping ones included.
pub fn find_all<'a>(s: &'a str, needle: &'a str) -> impl Iterator<Item = usize> + 'a {
    (0..s.len()).filter(move |&i| s.as_bytes()[i..].starts_with(needle.as_bytes()))
}

/// `/\b<word>\b/.test(s)`.
pub fn has_word(s: &str, word: &str) -> bool {
    find_all(s, word).any(|i| boundary(s, i) && boundary(s, i + word.len()))
}

/// `/^-[^-]*[<letters>]/.test(word)`: a short-flag cluster holding one of `letters`.
pub fn short_cluster_has(word: &str, letters: &str) -> bool {
    word.strip_prefix('-').is_some_and(|r| r.chars().take_while(|&c| c != '-').any(|c| letters.contains(c)))
}

/// `path.resolve(base, p)`: lexical, no trailing slash; a relative `base` starts at the
/// process cwd.
pub fn resolve(base: &str, p: &str) -> String {
    let joined = if p.starts_with('/') {
        p.to_string()
    } else if base.starts_with('/') {
        format!("{base}/{p}")
    } else {
        format!("{}/{base}/{p}", current_dir())
    };
    let mut parts: Vec<&str> = Vec::new();
    for c in joined.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `path.dirname` of a [`resolve`]d path (`/` is its own parent).
pub fn dirname(p: &str) -> &str {
    match p.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &p[..i],
    }
}

/// `fs.realpathSync(p)`: resolved lexically first, then links followed; `None` when it
/// does not exist.
pub fn realpath(p: &str) -> Option<String> {
    std::fs::canonicalize(resolve(&current_dir(), p)).ok().map(|r| r.to_string_lossy().into_owned())
}

pub fn current_dir() -> String {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "/".into())
}

/// `String(v ?? '')`.
pub fn string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
        other => other.to_string(),
    }
}

/// JavaScript truthiness.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `a ?? b`.
pub fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if a.is_null() {
        b
    } else {
        a
    }
}

/// `String(input.cwd || process.cwd())`.
pub fn cwd_of(input: &Value) -> String {
    let c = &input["cwd"];
    if truthy(c) {
        string(c)
    } else {
        current_dir()
    }
}

pub fn read_stdin() -> String {
    let mut raw = Vec::new();
    // A read error leaves what was read: it does not parse, and the caller refuses.
    let _ = std::io::stdin().read_to_end(&mut raw);
    String::from_utf8_lossy(&raw).into_owned()
}

/// `JSON.parse`. A lone surrogate escape (which `JSON.stringify` emits and serde_json
/// rejects) reads as U+FFFD, so such a command is still judged.
pub fn parse(raw: &str) -> Option<Value> {
    serde_json::from_str(&without_lone_surrogates(raw)).ok()
}

fn without_lone_surrogates(raw: &str) -> String {
    let b = raw.as_bytes();
    // The code unit of a `\uXXXX` escape starting at `i`.
    let unit = |i: usize| -> Option<u32> {
        let hex = b.get(i..i + 6)?.strip_prefix(b"\\u")?;
        hex.iter().try_fold(0, |n, &h| Some(n * 16 + (h as char).to_digit(16)?))
    };
    let mut out = raw.to_string();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        match unit(i) {
            Some(0xD800..=0xDBFF) if matches!(unit(i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                // Same length, so later offsets stay valid.
                out.replace_range(i..i + 6, "\\ufffd");
                i += 6;
            }
            Some(_) => i += 6,
            // Any other escape: skip the escaped character too (`\\u…` is literal text).
            None => i += 2,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_resolve_like_node() {
        let sp = |s| split_runs(s, |c| c == ' ');
        assert_eq!(sp("a  b"), ["a", "b"]);
        assert_eq!(sp(" a "), ["", "a", ""]);
        assert_eq!(sp(""), [""]);
        assert_eq!(resolve("/w/t", "./a/../b/"), "/w/t/b");
        assert_eq!(resolve("/w", "/etc/../x"), "/x");
        assert_eq!(resolve("/", "../.."), "/");
        assert_eq!((dirname("/a/b"), dirname("/a"), dirname("/")), ("/a", "/", "/"));
    }

    #[test]
    fn lone_surrogates_still_parse() {
        let v = parse(r#"{"a":"git \ud800 x","b":"\ud83d\ude00","c":"\\ud800","d":"\udc00\ud800"}"#).unwrap();
        assert_eq!(v["a"], "git \u{fffd} x");
        assert_eq!(v["b"], "😀");
        assert_eq!(v["c"], "\\ud800");
        assert_eq!(v["d"], "\u{fffd}\u{fffd}");
    }
}

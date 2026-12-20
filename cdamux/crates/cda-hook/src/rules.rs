//! Helpers the Claude text guard ([`crate::push_guard`], `--guard=text`) and the Fluffmind
//! rules share: real paths, secret words, `Bash(<glob>)` allow / deny rules, apply_patch files.

use crate::js;
use serde_json::Value;

/// Real path of `p`, or of its deepest existing parent joined with the rest.
pub fn realish(p: &str) -> String {
    let mut rest: Vec<&str> = Vec::new();
    let mut d = p;
    loop {
        if let Some(real) = js::realpath(d) {
            return rest.iter().rev().fold(real, |acc, name| js::resolve(&acc, name));
        }
        let parent = js::dirname(d);
        if parent == d {
            return p.to_string();
        }
        rest.push(d.rsplit('/').next().unwrap_or(""));
        d = parent;
    }
}

/// Same list as cdamux `CODEX_SECRET_PATHS` (the sandbox denies reading them too), under
/// `$HOME`, plus `$CODEX_HOME`.
fn secret_dirs() -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let in_home = [".ssh", ".gnupg", ".aws", ".config/gh", ".codex", ".git-credentials", ".netrc", ".config/git/credentials"];
    in_home
        .iter()
        .filter(|_| !home.is_empty())
        .map(|d| js::resolve(&home, d))
        .chain(std::env::var("CODEX_HOME").ok().filter(|c| !c.is_empty()))
        .collect()
}

fn under(p: &str, dir: &str) -> bool {
    p.strip_prefix(dir).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// True when `word` (or a `--flag=value` part of it) names a path under a secret dir, or
/// any `.codex` dir: `git mv x .codex/rules/…` would plant project rules that load if
/// someone marks the repo trusted.
pub fn secret_word(word: &str, cwd: &str) -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    let secrets = secret_dirs();
    std::iter::once(word).chain(word.split('=').skip(1)).any(|w| {
        if w.split('/').any(|s| s == ".codex") {
            return true;
        }
        if !(w.contains(['/', '~']) || w == "." || w == "..") {
            return false;
        }
        let expanded = match w.strip_prefix('~') {
            Some(r) if r.is_empty() || r.starts_with('/') => format!("{home}{r}"),
            _ => w.to_string(),
        };
        let p = js::resolve(cwd, &expanded);
        let real = realish(&p);
        secrets.iter().any(|s| under(&p, s) || under(&real, s) || under(&real, &realish(s)))
    })
}

/// A rule glob: literal text, and `*` for anything but a line end.
pub enum Part {
    Char(char),
    Any,
}

pub fn glob_matches(glob: &[Part], text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    // reach[i]: the parts read so far can end after i characters.
    let mut reach = vec![false; text.len() + 1];
    reach[0] = true;
    for part in glob {
        match part {
            Part::Char(c) => {
                for i in (0..=text.len()).rev() {
                    reach[i] = i > 0 && reach[i - 1] && text[i - 1] == *c;
                }
            }
            Part::Any => {
                for i in 1..=text.len() {
                    reach[i] = reach[i] || (reach[i - 1] && !js::is_line_end(text[i - 1]));
                }
            }
        }
    }
    reach[text.len()]
}

/// The inside of a `<tool>(…)` rule.
fn rule_body<'a>(rule: &'a Value, open: &str) -> Option<&'a str> {
    rule.as_str()?.strip_prefix(open)?.strip_suffix(')').filter(|g| !g.contains(js::is_line_end))
}

/// `Bash(<glob>)` rules (`*` matches anything, as in Claude Code). `Err` when the list is
/// there but is not a list: the allowlist cannot be read.
pub fn bash_rules(list: &Value) -> Result<Vec<Vec<Part>>, ()> {
    let rules = match list {
        Value::Null => return Ok(Vec::new()),
        Value::Array(a) => a,
        _ => return Err(()),
    };
    Ok(rules
        .iter()
        .filter_map(|r| rule_body(r, "Bash("))
        .map(|g| g.chars().map(|c| if c == '*' { Part::Any } else { Part::Char(c) }).collect())
        .collect())
}

/// The files an apply_patch envelope adds, updates, deletes or moves to.
pub fn patch_files(patch: &str) -> Vec<&str> {
    patch
        .split(js::is_line_end)
        .filter_map(|line| {
            let header = line.strip_prefix("*** ")?;
            ["Add File: ", "Update File: ", "Delete File: ", "Move to: "]
                .iter()
                .find_map(|h| header.strip_prefix(h))
                .filter(|f| !f.is_empty())
                .map(js::trim)
        })
        .collect()
}

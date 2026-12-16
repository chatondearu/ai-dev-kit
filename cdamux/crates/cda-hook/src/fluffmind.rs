//! Fluffmind rules of the worker guards (ADR-019 amendment 2026-12-16; fluffmind ADR-034).
//!
//! - K3, mapped folder: in a repo whose root holds `.fluffmind.toml`, Edit / Write /
//!   MultiEdit / NotebookEdit / apply_patch and the shell writes `>`, `>>`, `tee`, `mv`,
//!   `rm`, `cp` (destination), `git add|rm|mv|restore`, `git checkout -- <path>` and the
//!   files of a `git apply` patch whose target lies under the mapped `folder` (or is the
//!   mapping file itself) are refused: notes change through skill `cda-fluffmind`. Reads
//!   stay allowed.
//!   A convenience for guarded agents, not the boundary: the shell parse below is rough
//!   (no `$`, glob or heredoc expansion), other writers are unguarded, and the repo's
//!   `mapped-folder` PR check is the boundary.
//! - K5, CLI: a worker runs `fluffmind note …`, `outbox list|retry` and `agent status`;
//!   `outbox apply|drop`, `agent login` and `--yes` are the user's (ask); `serve`, `mcp`,
//!   the bare `fluffmind`, `--data-dir` and anything else are refused.

use crate::codex_guard::{patch_files, realish};
use crate::js;
use serde_json::Value;
use std::io::Read;
use std::path::Path;

/// The mapping file at a repo root (fluffmind `cli.rs` `MAPPING_FILE`).
const MAPPING_FILE: &str = ".fluffmind.toml";
/// fluffmind `MAPPING_MAX`: a mapping file is a few lines.
const MAPPING_MAX: u64 = 64 * 1024;

/// The `folder` of a `.fluffmind.toml` text, `""` for the vault root (fluffmind's default),
/// no trailing `/`. `None` when the text cannot be read as a mapping or the folder is not a
/// vault-relative path (fluffmind `check_id`: no leading `/`, backslash, empty or dot
/// segment such as `..`): no guard then, never a crash.
pub fn parse_folder(text: &str) -> Option<String> {
    // shortcut: no TOML parser (cda-hook stays std + serde_json, PRD-533): another key's
    // multi-line array or `"""` / `'''` string is skipped by bracket / quote counting.
    let mut folder = None;
    let mut depth = 0i64; // open `[` of a multi-line array
    let mut in_string: Option<&str> = None; // open multi-line string delimiter
    for line in text.lines().map(str::trim) {
        if let Some(q) = in_string {
            if line.matches(q).count() % 2 == 1 {
                in_string = None;
            }
            continue;
        }
        if depth > 0 {
            depth += line.matches('[').count() as i64 - line.matches(']').count() as i64;
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // The keys fluffmind reads are top-level.
        if line.starts_with('[') {
            break;
        }
        let (key, value) = line.split_once('=')?;
        if key.trim().trim_matches(['"', '\'']) != "folder" {
            let value = value.trim();
            in_string = ["\"\"\"", "'''"].into_iter().find(|q| value.matches(q).count() % 2 == 1);
            if value.starts_with('[') {
                depth = value.matches('[').count() as i64 - value.matches(']').count() as i64;
            }
            continue;
        }
        if folder.is_some() {
            return None; // a duplicate key is not valid TOML
        }
        folder = Some(string_value(value.trim())?);
    }
    let folder = folder.unwrap_or_default();
    let folder = folder.trim_end_matches('/');
    let bad = folder.starts_with('/')
        || folder.contains(['\\', '\0'])
        || (!folder.is_empty() && folder.split('/').any(|s| s.is_empty() || s.starts_with('.')));
    (!bad).then(|| folder.to_string())
}

/// A one-line TOML string (`"…"` without escapes, or `'…'`), maybe followed by a comment.
fn string_value(v: &str) -> Option<String> {
    let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let (inner, rest) = v[1..].split_once(q)?;
    let rest = rest.trim();
    let clean = (rest.is_empty() || rest.starts_with('#')) && !(q == '"' && inner.contains('\\'));
    clean.then(|| inner.to_string())
}

/// The mapped folder (absolute) of the repo root `root`, if it holds a readable mapping: a
/// regular file (never a link, like fluffmind) of at most 64 KiB.
fn mapped_dir(root: &Path) -> Option<String> {
    let file = root.join(MAPPING_FILE);
    if !std::fs::symlink_metadata(&file).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(&file).ok()?.take(MAPPING_MAX + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAPPING_MAX {
        return None;
    }
    let folder = parse_folder(&text)?;
    let root = root.to_string_lossy();
    Some(if folder.is_empty() { root.into_owned() } else { format!("{root}/{folder}") })
}

fn under(p: &str, dir: &str) -> bool {
    p.strip_prefix(dir).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// What a write to `abs` (an absolute path) would change, as written and with links
/// resolved: the mapped folder it lies under (the repo root itself included), or the
/// mapping file (rewriting `folder` would free the old one). The repo is the nearest
/// ancestor holding `.git`, `abs` itself included.
fn protected(abs: &str) -> Option<String> {
    [abs.to_string(), realish(abs)].into_iter().find_map(|p| {
        let root = Path::new(&p).ancestors().find(|d| d.join(".git").exists())?;
        let dir = mapped_dir(root)?;
        let file = root.join(MAPPING_FILE);
        if Path::new(&p) == file {
            return Some(format!("the Fluffmind mapping file {}: only the user changes it", file.display()));
        }
        under(&p, &dir).then(|| {
            format!(
                "under {dir}, the folder {MAPPING_FILE} maps to a Fluffmind vault: change notes through skill \
                 cda-fluffmind (fluffmind note write|create|patch|move …), never by hand; reads stay allowed"
            )
        })
    })
}

/// `~` and `~/…` as `$HOME`.
fn expand(w: &str) -> String {
    match w.strip_prefix('~') {
        Some(r) if r.is_empty() || r.starts_with('/') => format!("{}{r}", std::env::var("HOME").unwrap_or_default()),
        _ => w.to_string(),
    }
}

/// Why writing `target` (relative to `cwd`) is refused.
fn target_reason(cwd: &str, target: &str) -> Option<String> {
    if target.is_empty() {
        return None;
    }
    let what = protected(&js::resolve(cwd, &expand(target)))?;
    Some(format!("{target} is {what}"))
}

enum Tok {
    Word(String),
    /// A file a redirect writes.
    Out(String),
}

/// Simple commands of a shell line, roughly: quotes and backslashes removed, split on `;`
/// `&` `|` newline and parens; `>` `>>` `>|` `&>` targets kept apart, fd duplications
/// (`2>&1`) and input redirects dropped. No expansion: a `$x` target is checked as written.
fn segments(cmd: &str) -> Vec<Vec<Tok>> {
    #[derive(PartialEq)]
    enum Next {
        Arg,
        Out,
        Skip,
    }
    let mut segs: Vec<Vec<Tok>> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut next = Next::Arg;
    let mut chars = cmd.chars().peekable();
    let finish = |segs: &mut Vec<Vec<Tok>>, word: &mut Option<String>, next: &mut Next, quoted: &mut bool| {
        if let Some(w) = word.take() {
            let tok = match next {
                Next::Out if !(w == "-" || w.bytes().all(|b| b.is_ascii_digit())) => Some(Tok::Out(w)),
                Next::Arg => Some(Tok::Word(w)),
                _ => None,
            };
            segs.last_mut().unwrap().extend(tok);
            *next = Next::Arg;
        }
        *quoted = false;
    };
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next().filter(|n| *n != '\n') {
                    word.get_or_insert_with(String::new).push(n);
                }
            }
            '\'' | '"' => {
                quoted = true;
                let w = word.get_or_insert_with(String::new);
                while let Some(n) = chars.next() {
                    match n {
                        n if n == c => break,
                        '\\' if c == '"' => w.extend(chars.next()),
                        n => w.push(n),
                    }
                }
            }
            '>' | '<' => {
                // Digits right before a redirect are its fd number.
                if !quoted && word.as_ref().is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit())) {
                    word = None;
                }
                finish(&mut segs, &mut word, &mut next, &mut quoted);
                if c == '<' {
                    while chars.next_if(|n| *n == '<').is_some() {}
                    next = Next::Skip;
                } else {
                    let _ = chars.next_if(|n| *n == '>' || *n == '|');
                    let _ = chars.next_if_eq(&'&');
                    next = Next::Out;
                }
            }
            '&' if chars.peek() == Some(&'>') => {
                finish(&mut segs, &mut word, &mut next, &mut quoted);
                chars.next();
                let _ = chars.next_if_eq(&'>');
                next = Next::Out;
            }
            ';' | '&' | '|' | '\n' | '(' | ')' => {
                finish(&mut segs, &mut word, &mut next, &mut quoted);
                if !segs.last().unwrap().is_empty() {
                    segs.push(Vec::new());
                }
            }
            c if c.is_whitespace() => finish(&mut segs, &mut word, &mut next, &mut quoted),
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    finish(&mut segs, &mut word, &mut next, &mut quoted);
    segs
}

/// Arguments that are not options (all of them after `--`).
fn operands(args: &[String]) -> Vec<String> {
    match args.iter().position(|a| a == "--") {
        Some(i) => args[..i].iter().filter(|a| !a.starts_with('-')).chain(&args[i + 1..]).cloned().collect(),
        None => args.iter().filter(|a| !a.starts_with('-')).cloned().collect(),
    }
}

/// `cp`'s destination: `-t <dir>` / `--target-directory=<dir>`, else its last operand.
fn cp_dest(args: &[String]) -> Vec<String> {
    for (i, a) in args.iter().enumerate() {
        if a == "-t" || a == "--target-directory" {
            return args.get(i + 1).cloned().into_iter().collect();
        }
        if let Some(d) = a.strip_prefix("--target-directory=").or_else(|| a.strip_prefix("-t").filter(|d| !d.is_empty())) {
            return vec![d.to_string()];
        }
    }
    operands(args).pop().into_iter().collect()
}

/// The files a patch writes (`---` / `+++` / rename / copy headers, `a/` `b/` dropped), as
/// paths from the repo top; a patch file that cannot be read names none.
fn patch_targets(patch: &Path) -> Vec<String> {
    let mut text = String::new();
    let read = std::fs::File::open(patch).and_then(|f| f.take(8 << 20).read_to_string(&mut text));
    if read.is_err() {
        return Vec::new();
    }
    text.lines()
        .filter_map(|l| {
            ["--- ", "+++ ", "rename from ", "rename to ", "copy to "].iter().find_map(|h| l.strip_prefix(h))
        })
        .map(|p| p.split('\t').next().unwrap_or(p).trim())
        .filter(|p| *p != "/dev/null" && !p.is_empty())
        .map(|p| p.strip_prefix("a/").or_else(|| p.strip_prefix("b/")).unwrap_or(p).to_string())
        .collect()
}

/// The dir and paths `git [-C dir …] add|rm|mv|restore|checkout -- |apply` writes or stages
/// (`apply`: absolute paths from the repo top of `dir`).
fn git_targets(args: &[String], cwd: &str) -> (String, Vec<String>) {
    let mut dir = cwd.to_string();
    let mut i = 0;
    while let Some(a) = args.get(i).filter(|a| a.starts_with('-')) {
        match a.as_str() {
            "-C" => {
                dir = js::resolve(&dir, &expand(args.get(i + 1).map_or("", String::as_str)));
                i += 2;
            }
            "-c" | "--git-dir" | "--work-tree" | "--namespace" => i += 2,
            _ => i += 1,
        }
    }
    let rest = args.get(i + 1..).unwrap_or_default();
    let targets = match args.get(i).map(String::as_str) {
        Some("add" | "rm" | "mv" | "restore") => operands(rest),
        Some("checkout") => rest.iter().skip_while(|a| *a != "--").skip(1).cloned().collect(),
        Some("apply") => {
            let top = Path::new(&dir).ancestors().find(|d| d.join(".git").exists()).map(|d| d.to_string_lossy().into_owned());
            let top = top.unwrap_or_else(|| dir.clone());
            operands(rest)
                .iter()
                .flat_map(|p| patch_targets(Path::new(&js::resolve(&dir, &expand(p)))))
                .map(|p| js::resolve(&top, &p))
                .collect()
        }
        _ => Vec::new(),
    };
    (dir, targets)
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Why the shell line `cmd`, run from `cwd`, may not run: a write under a mapped folder.
pub fn bash_reason(cmd: &str, cwd: &str) -> Option<String> {
    let mut cwd = cwd.to_string();
    for seg in segments(cmd) {
        let mut words = Vec::new();
        for tok in seg {
            match tok {
                Tok::Out(f) => {
                    if let Some(why) = target_reason(&cwd, &f) {
                        return Some(why);
                    }
                }
                Tok::Word(w) => words.push(w),
            }
        }
        let start = words.iter().position(|w| !is_assignment(w)).unwrap_or(words.len());
        let Some((prog, args)) = words[start..].split_first() else { continue };
        let (dir, targets) = match prog.rsplit('/').next().unwrap_or("") {
            "cd" => {
                if let Some(d) = args.first() {
                    cwd = js::resolve(&cwd, &expand(d));
                }
                continue;
            }
            "tee" | "rm" | "mv" => (cwd.clone(), operands(args)),
            "cp" => (cwd.clone(), cp_dest(args)),
            "git" => git_targets(args, &cwd),
            _ => continue,
        };
        if let Some(why) = targets.iter().find_map(|t| target_reason(&dir, t)) {
            return Some(why);
        }
    }
    None
}

/// K3 for one tool call (`tool_input` of the hook payload, `cwd` the tool's working dir).
pub fn tool_reason(tool: &str, input: &Value, cwd: &str) -> Option<String> {
    match tool {
        "Bash" => input["command"].as_str().and_then(|c| bash_reason(c, cwd)),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch" => {
            let named = [&input["file_path"], &input["notebook_path"]].into_iter().filter_map(Value::as_str);
            let patched = input["command"].as_str().map(patch_files).unwrap_or_default();
            named.chain(patched).find_map(|f| target_reason(cwd, f))
        }
        _ => None,
    }
}

/// The stderr line of a K3 refusal.
pub fn message(why: &str) -> String {
    format!("fluffmind guard: {why} (ADR-019, fluffmind ADR-034).")
}

/// True when `word` names the fluffmind CLI (bare or by path).
pub fn is_cli(word: &str) -> bool {
    word.rsplit('/').next() == Some("fluffmind")
}

/// K5: why a worker may not run `fluffmind <args>`.
pub fn cli_reason(args: &[String]) -> Option<String> {
    let ask = |what: &str| {
        Some(format!(
            "{what} is the user's decision: ask them through cdamux msg send --to <parent> --kind ask, never run it yourself"
        ))
    };
    let deny = |what: &str| {
        Some(format!(
            "{what} is not for workers: they run only fluffmind note …, outbox list|retry and agent status; \
             Fluffmind's lifecycle and data dir are the user's"
        ))
    };
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if a.iter().any(|x| x.starts_with("--data-dir")) {
        return deny("fluffmind --data-dir");
    }
    if a.contains(&"--yes") {
        return ask("fluffmind … --yes");
    }
    match a.as_slice() {
        ["note", ..] | ["outbox", "list" | "retry", ..] | ["agent", "status", ..] => None,
        ["outbox", sub @ ("apply" | "drop"), ..] | ["agent", sub @ "login", ..] => ask(&format!("fluffmind {} {sub}", a[0])),
        [] => deny("the bare fluffmind (the desktop app)"),
        [first, ..] => deny(&format!("fluffmind {first}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_folder_parse() {
        assert_eq!(parse_folder("vault = \"v\"\nfolder = \"foam\"\n").as_deref(), Some("foam"));
        assert_eq!(parse_folder("folder = 'docs/memory/' # mapped\n").as_deref(), Some("docs/memory"));
        assert_eq!(parse_folder("vault = \"v\"\n[extra]\nfolder = \"x\"\n").as_deref(), Some(""), "tables do not count");
        assert_eq!(parse_folder("vault = \"v\"\n").as_deref(), Some(""), "default: the vault root");
        let multi = "vault = \"v\"\nextra = [\n  \"a\",\n  [\"b\"],\n]\nnote = \"\"\"\nfolder = \"evil\"\nplain line\n\"\"\"\nfolder = \"foam\"\n";
        assert_eq!(parse_folder(multi).as_deref(), Some("foam"), "multi-line values of other keys are skipped");
        for bad in [
            "folder = \"../x\"",
            "folder = \"/abs\"",
            "folder = \"a/.hidden\"",
            "folder = \"a//b\"",
            "folder = \"a\\\\b\"",
            "folder = 1",
            "folder = \"a\" junk",
            "folder = \"a\"\nfolder = \"b\"",
            "not toml at all",
            "folder = \"\"\"x\"\"\"",
        ] {
            assert_eq!(parse_folder(bad), None, "{bad}");
        }
    }

    #[test]
    fn shell_targets() {
        let outs = |cmd: &str| -> Vec<String> {
            segments(cmd).into_iter().flatten().filter_map(|t| if let Tok::Out(f) = t { Some(f) } else { None }).collect()
        };
        assert_eq!(outs("echo x > a 2>&1 >> 'b c' &>d 1>|e < in"), ["a", "b c", "d", "e"]);
        assert_eq!(outs("cat <<EOF"), Vec::<String>::new());
        assert_eq!(cp_dest(&["-r".into(), "a".into(), "b".into()]), ["b"]);
        assert_eq!(cp_dest(&["-t".into(), "d".into(), "a".into()]), ["d"]);
        let (dir, t) = git_targets(&["-C".into(), "sub".into(), "add".into(), "-A".into(), "x".into()], "/r");
        assert_eq!((dir.as_str(), t), ("/r/sub", vec!["x".to_string()]));
        let v = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(git_targets(&v("checkout main -- foam/x.md"), "/r").1, ["foam/x.md"]);
        assert!(git_targets(&v("checkout main"), "/r").1.is_empty(), "a branch switch names no path");
        assert_eq!(git_targets(&v("restore --staged foam/x.md"), "/r").1, ["foam/x.md"]);
    }

    #[test]
    fn cli_forms() {
        let r = |s: &str| cli_reason(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        for ok in ["note read foam/index", "note write foam/x --file /tmp/x --expect h", "outbox list", "outbox retry", "agent status"] {
            assert_eq!(r(ok), None, "{ok}");
        }
        for ask in ["outbox apply e1", "outbox drop e1", "agent login", "agent login --desktop", "note move a b --yes"] {
            assert!(r(ask).is_some_and(|m| m.contains("--kind ask")), "{ask}");
        }
        for deny in ["", "serve", "mcp", "--port 9000", "agent logout", "outbox applyx", "note read x --data-dir=/d"] {
            assert!(r(deny).is_some_and(|m| m.contains("not for workers")), "{deny:?}");
        }
    }
}

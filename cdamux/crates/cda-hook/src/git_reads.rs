//! Closed git read forms of the worker push guard (ADR-019 amendment 2026-12-31, read-only
//! allowlist). Every flag is listed: an unlisted or abbreviated one is not a read form. The
//! template allow rules are text prefixes, so the guard refuses every other form.

use crate::js;
use crate::push_guard::git_run;
use std::path::Path;

/// Subcommands with an allow rule that only these forms may use.
pub const MODELED: [&str; 5] = ["grep", "branch", "ls-remote", "worktree", "for-each-ref"];

const GREP_FORM: &str = "git grep [-n -i -l -L -c -E -F -P -w -h -H -o -v] [-e <pat>] [-A|-B|-C <n>] \
[--cached] [--untracked] <pat> [-- <paths>], quoted globs, one literal line";
const BRANCH_FORM: &str = "git branch [--show-current | --list <pat>… | --merged|--no-merged [<rev>]] \
[-r] [-a] [-v|-vv], one literal line";
const LS_REMOTE_FORM: &str = "git ls-remote [--heads|--branches|--tags|--refs|--exit-code|--symref] origin \
[<pat>…], one literal line";
const WORKTREE_FORM: &str = "git worktree list [--porcelain]";
const FOR_EACH_REF_FORM: &str = "git for-each-ref [--count=<n>] [--sort=<key>] [--merged|--no-merged|--contains|\
--no-contains|--points-at[=<rev>]] [--format=<%(atom) fields>] [<pat>…], one literal line";

pub const SIBLING_FORM: &str = "read a sibling worktree as one literal command: git -C <abs path> \
log|rev-parse|branch --show-current|worktree list [--porcelain], or git --no-optional-locks -C \
<abs path> status [--porcelain|-s|-sb] | diff --stat|--name-only --no-ext-diff --no-textconv [<rev>]";

pub fn form(sub: &str) -> &'static str {
    match sub {
        "grep" => GREP_FORM,
        "branch" => BRANCH_FORM,
        "ls-remote" => LS_REMOTE_FORM,
        "worktree" => WORKTREE_FORM,
        _ => FOR_EACH_REF_FORM,
    }
}

/// Whether `git <args>` is one of the [`MODELED`] read forms.
pub fn accepted(args: &[String]) -> bool {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.split_first() {
        Some((&"grep", rest)) => grep(rest),
        Some((&"branch", rest)) => branch(rest),
        Some((&"ls-remote", rest)) => ls_remote(rest),
        Some((&"worktree", rest)) => matches!(rest, ["list"] | ["list", "--porcelain"]),
        Some((&"for-each-ref", rest)) => rest.iter().all(|x| for_each_ref_word(x)),
        _ => false,
    }
}

/// Never `-O` / `--open-files-in-pager` (runs a program), `--textconv`, `--ext-grep`,
/// `--no-index`, `-f`.
fn grep(a: &[&str]) -> bool {
    let mut i = 0;
    while i < a.len() {
        let x = a[i];
        i += 1;
        if x == "--" {
            return true; // pathspecs
        }
        if x.starts_with("--") {
            if !["--cached", "--untracked"].contains(&x) {
                return false;
            }
        } else if x.len() > 1 && x.starts_with('-') {
            for (j, c) in x.char_indices().skip(1) {
                match c {
                    'e' | 'A' | 'B' | 'C' => {
                        if j + 1 == x.len() {
                            i += 1; // the value is the next word
                        }
                        break;
                    }
                    c if "nilLcEFPwhHov".contains(c) || c.is_ascii_digit() => {}
                    _ => return false,
                }
            }
        }
    }
    true
}

/// A name may only follow `--list`, or be the one revision of `--merged|--no-merged`:
/// anywhere else it would create a branch.
fn branch(a: &[&str]) -> bool {
    if a == ["--show-current"] {
        return true;
    }
    let (flags, names): (Vec<&str>, Vec<&str>) = a.iter().partition(|x| x.starts_with('-'));
    // --merged and --contains force list mode, so their one name is a revision.
    let listed = [
        "--list", "-r", "--remotes", "-a", "--all", "-v", "-vv", "--verbose", "--merged", "--no-merged", "--contains",
        "--no-contains",
    ];
    let has = |f: &str| flags.contains(&f);
    let merged = has("--merged") || has("--no-merged") || has("--contains") || has("--no-contains");
    flags.iter().all(|f| listed.contains(f)) && (has("--list") || names.len() <= usize::from(merged))
}

/// `origin` only, literally: no URL, path or `ext::` remote, no `--upload-pack`.
fn ls_remote(a: &[&str]) -> bool {
    let flags = ["--heads", "--branches", "--tags", "--refs", "--exit-code", "--symref"];
    let Some(at) = a.iter().position(|x| !flags.contains(x)) else { return false };
    a[at] == "origin" && a[at + 1..].iter().all(|x| !x.starts_with('-'))
}

/// No `--shell|--perl|--python|--tcl`, and no signature atom or key: it runs `gpg.program`.
fn for_each_ref_word(x: &str) -> bool {
    let only = |v: &str, extra: &str| {
        v.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c)) && !v.contains("signature")
    };
    if !x.starts_with('-') {
        return true; // a pattern, or the revision of the flag before it
    }
    let (flag, value) = x.split_once('=').map_or((x, None), |(f, v)| (f, Some(v)));
    match (flag, value) {
        ("--count", Some(n)) => !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
        ("--sort", Some(key)) => only(key, "-:_*"),
        ("--format", Some(f)) => only(f, "%():.,/_ -"),
        ("--merged" | "--no-merged" | "--contains" | "--no-contains" | "--points-at", _) => true,
        _ => false,
    }
}

/// A revision as `git -C … log|rev-parse|diff` takes it. Never a path outside the tree:
/// `git diff` of two such paths compares any files (`--no-index` implied).
fn is_rev(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['-', '/', '~'])
        && s.chars().all(|c| js::is_word(c) || "./~^@-".contains(c))
        && !s.split('/').any(|p| p == "..")
}

/// A listed sibling read: the worktree path, and whether git looks at its files.
pub struct Sibling<'a> {
    pub path: &'a str,
    pub reads_tree: bool,
}

/// `w` is the argv after `git`.
pub fn sibling(w: &[String]) -> Option<Sibling<'_>> {
    let w: Vec<&str> = w.iter().map(String::as_str).collect();
    let (no_locks, w) = match w.split_first() {
        Some((&"--no-optional-locks", rest)) => (true, rest),
        _ => (false, &w[..]),
    };
    let ["-C", path, sub, args @ ..] = w else { return None };
    // status and diff rewrite the sibling's index unless told not to; nothing else needs it.
    let reads_tree = matches!(*sub, "status" | "diff");
    if no_locks != reads_tree {
        return None;
    }
    let ok = match *sub {
        "status" => args.iter().all(|a| ["--porcelain", "-s", "-sb", "--short", "--branch"].contains(a)),
        "log" => log(args),
        "rev-parse" => args.iter().all(|a| {
            ["--show-toplevel", "--git-dir", "--git-common-dir", "--abbrev-ref", "--short"].contains(a) || is_rev(a)
        }),
        "diff" => {
            let has = |f: &str| args.contains(&f);
            (has("--stat") || has("--name-only"))
                && has("--no-ext-diff")
                && has("--no-textconv")
                && args.iter().all(|a| {
                    ["--stat", "--name-only", "--no-ext-diff", "--no-textconv", "--cached"].contains(a) || is_rev(a)
                })
        }
        "branch" => args == ["--show-current"],
        "worktree" => matches!(args, ["list"] | ["list", "--porcelain"]),
        _ => false,
    };
    ok.then_some(Sibling { path, reads_tree })
}

/// No patch or pickaxe flag, so no external diff or textconv runs.
fn log(a: &[&str]) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut i = 0;
    while i < a.len() {
        let x = a[i];
        i += 1;
        if x == "-n" {
            if !a.get(i).is_some_and(|n| number(n)) {
                return false;
            }
            i += 1;
        } else if !(["--oneline", "--no-merges", "--decorate", "--stat", "--name-only"].contains(&x)
            || x.strip_prefix('-').is_some_and(number)
            || is_rev(x))
        {
            return false;
        }
    }
    true
}

/// Why `path` is not a worktree git may be pointed at from `cwd` (the worker's own repo).
/// git runs inside it only after its `.git` is shown to lead to the worker's own repo: the
/// sibling's worker can rewrite that file, and another git dir's config runs programs.
pub fn tree_reason(path: &str, reads_tree: bool, cwd: &str) -> Option<String> {
    let no = |why: &str| Some(format!("git -C {path}: {why}"));
    let literal = path.starts_with('/')
        && !path.ends_with('/')
        && path.chars().all(|c| js::is_word(c) || "./@+,:%=-".contains(c))
        && !path.split('/').any(|s| s == "..");
    let Some(real) = literal.then(|| js::realpath(path)).flatten() else {
        return no("name a worktree of this repo by its absolute path");
    };
    let (status, list) = git_run(cwd, &["worktree", "list", "--porcelain"]);
    let listed = status == 0
        && list.lines().filter_map(|l| l.strip_prefix("worktree ")).any(|p| js::realpath(p).as_ref() == Some(&real));
    if !listed {
        return no("not a worktree of this repo (git worktree list)");
    }
    let (status, common) = git_run(cwd, &["rev-parse", "--git-common-dir"]);
    let common = (status == 0).then(|| Path::new(cwd).join(common).canonicalize().ok()).flatten();
    let Some(common) = common else { return no("the common git dir cannot be read") };
    let dot = Path::new(&real).join(".git");
    let git_dir = if dot.is_dir() {
        dot.canonicalize().ok().filter(|d| *d == common)
    } else {
        std::fs::read_to_string(&dot)
            .ok()
            .and_then(|s| Path::new(&real).join(s.trim_end().strip_prefix("gitdir: ")?).canonicalize().ok())
            .filter(|d| d.parent() == Some(common.join("worktrees").as_path()))
            .filter(|d| {
                std::fs::read_to_string(d.join("commondir"))
                    .is_ok_and(|c| d.join(c.trim_end()).canonicalize().is_ok_and(|c| c == common))
            })
    };
    let Some(git_dir) = git_dir else { return no("its .git does not lead to this repo") };
    // Per-worktree config could name a program (core.fsmonitor …) for that tree only.
    let worktree_config = git_run(cwd, &["config", "--type=bool", "--get", "extensions.worktreeConfig"]).1 == "true";
    if worktree_config || git_dir.join("config.worktree").symlink_metadata().is_ok() {
        return no("per-worktree git config is not allowed");
    }
    // status and diff run git inside each submodule, with that directory's own config.
    if reads_tree {
        let (status, index) = git_run(&real, &["--no-optional-locks", "ls-files", "--stage"]);
        if status != 0 || index.lines().any(|l| l.starts_with("160000 ")) {
            return no("it holds a submodule (or its index cannot be read): use log");
        }
    }
    None
}

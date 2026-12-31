//! Worker push guard (ADR-019): Claude Code PreToolUse hook on Bash, wired by the rendered
//! worker `--settings` file as
//! `cda-hook push-guard <own> <default> <worktree> <kit> [--cdamux-home=<dir>]
//! [--issue-create] [--allow=<prefix>]…`.
//!
//! Writer-flow forms (amendment 2026-12-11), each one plain line from the worktree's own
//! repo: `rm [-f] <untracked file of the worktree>…` ([`Guard::rm_reason`]; every other `rm`
//! line is refused) and the kit's `foam-board.sh` in its listed forms
//! ([`Guard::board_reason`]). `--body-file` may also name a scratch file
//! ([`Guard::scratch_file`]); `gh issue create` needs `--issue-create` (planner workers).
//!
//! Fluffmind (amendment 2026-12-16, [`crate::fluffmind`]): the template also hooks Edit /
//! Write / MultiEdit / NotebookEdit here, and every call that writes under a repo's mapped
//! folder is refused (K3); `fluffmind` lines are held to the worker forms (K5).
//!
//! Reads (amendment 2026-12-31 (b)): a literal line of pure readers ([`is_pure_reader`]) is
//! allowed before every text rule, so a word in an argument of `grep`, `cat`, `git log` or
//! `cdamux msg` is not a command. The closed git read forms are in [`crate::git_reads`];
//! `git -C` reads only a worktree of the same repo, and `gh api …/compare/…` only the own
//! repo ([`Guard::compare_reason`]). `--flake-ref=<ref>` arguments list the remote flakes
//! `nix flake metadata|show` may name.
//!
//! `git apply` runs only as a plain line inside the worktree's own repo
//! ([`Guard::apply_reason`]). Extra `--allow=<prefix>` arguments (cdamux
//! `[worker.projects]`) let one plain line starting with that prefix past the runner and
//! tool-form rules, after the push and gh rules.
//!
//! Strict whitelist, no shell parsing (owner decision 2026-11-24: every tokenizer had
//! bypasses). A command whose text mentions push / send-pack / receive-pack (quotes and
//! backslashes removed, any case) runs only as one plain line without shell metacharacters:
//!
//! ```text
//! git push [-u|--set-upstream] [--force-with-lease[=refs/heads/<own>[:<40-hex sha>]]]
//!   origin HEAD:refs/heads/<own>
//! ```
//!
//! only (an explicit destination: no refmap, symref or upstream picks it), and only with
//! no push-redirecting git state ([`Guard::push_state_reason`], fail closed).
//!
//! Repo tooling with a shell, node or a command runner in it (`bash|sh|./|scripts/<file>`,
//! `node <file>`, `mise exec --` / `nix develop [.#<attr>] -c` + cargo, make, just,
//! npm|pnpm run …) follows the same plain-line rule, files inside the worktree
//! (`mise ls-remote|registry|install` only in their listed forms); read-only kit scripts, and
//! `migrate-layout.sh` on the worker's own worktree, run only in their listed forms; flake
//! maintenance (`nix flake update|lock|check`,
//! `nix build|eval .#<attr>`) only in its listed forms from the worktree. Git with `$`,
//! backticks, globs, xargs or eval, git alias / config-env / include, `gh` outside its
//! allowlist ([`Guard::gh_reason`]: no merge, alias, extension, api write…),
//! `rg --pre|--hostname-bin`, `git --output` and `git format-patch` are refused. Exit 2
//! with the reason on stderr.
//!
//! Literal fast path (owner GO 2026-12-01): a line of literal words only (no expansion,
//! redirect, heredoc or comment) whose every command is a listed reader or a listed git /
//! gh / cdamux subcommand is judged by its argv, not by words inside its arguments; push
//! detection above it stays text-only except for pure readers, and any other line keeps the
//! text rules.
//!
//! rtk (amendment 2026-12-12, [`crate::rtk`]): an rtk command runs only as one literal
//! line, judged as the argv it runs, and needs `--settings=<file>` so that argv must also
//! match the worker allow rules and no deny rule. The hook then answers `allow` with the
//! command to run, and rewrites an allowed, covered command to its rtk form.
//!
//! Text is not a sandbox: a script the worker writes can still push; branch protection is
//! the real guard.

use crate::rules::{bash_rules, glob_matches, secret_word};
use crate::{fluffmind, git_reads, js, rtk};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};

const BOARD_SCRIPT: &str = "skills/core/cda-kanban/scripts/foam-board.sh";
const BOARD_STATUS: [&str; 5] = ["backlog", "ready", "in-progress", "in-review", "done"];
const BOARD_FORM: &str = "run the kit's foam-board.sh as one plain line: list-ready [--json] | path <id> | \
reconcile | claim <id> | set-status <id> <status>, <id> with no slash";
const RM_FORM: &str = "rm runs only as one plain line: rm [-f] <untracked file of the worktree>… (no -r, -d or glob)";
/// Subdirectories of the cdamux home that hold keys or an agent's login.
const CDAMUX_PRIVATE: [&str; 5] = ["keys", "settings", "codex", "sandbox", "rtk"];

/// `[A-Za-z0-9][A-Za-z0-9._-]*`. No slash: foam-board.sh takes a path as an id and would
/// rewrite that file.
fn is_card_id(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.chars().all(|c| js::is_word(c) || ".-".contains(c))
}

/// `foam-board.sh` by absolute path or `~/`. A relative path is a script of the worktree.
fn is_board_path(s: &str) -> bool {
    s.ends_with("/foam-board.sh") && (s.starts_with('/') || s.starts_with("~/"))
}

/// The command name of each segment of `flat` and the word after it, past keywords,
/// assignments, redirections and, for git, `--no-pager` / `-P`.
fn command_words(flat: &str) -> Vec<(String, String)> {
    // `2>&1` and `>|f` are one redirection, not two segments.
    let flat = flat.replace(">&", ">").replace("<&", "<").replace(">|", ">");
    js::split_runs(&flat, |c| ";&|(){}\n".contains(c))
        .into_iter()
        .filter_map(|seg| {
            let mut w = seg.split(js::is_space).filter(|w| !w.is_empty());
            let mut word = move || {
                while let Some(x) = w.next() {
                    if x.find(['<', '>']).is_some_and(|i| x[..i].bytes().all(|b| b.is_ascii_digit())) {
                        // A bare `>` or `2>>` takes the next word as its target.
                        if x.ends_with(['<', '>']) {
                            w.next();
                        }
                        continue;
                    }
                    return Some(x);
                }
                None
            };
            while let Some(x) = word() {
                if KEYWORDS.contains(&x) || is_assignment(x) {
                    continue;
                }
                let mut next = word();
                while x == "git" && matches!(next, Some("--no-pager" | "-P")) {
                    next = word();
                }
                return Some((x.to_string(), next.unwrap_or("").to_string()));
            }
            None
        })
        .collect()
}

/// Any of these makes a line more than one plain command.
fn has_meta(s: &str) -> bool {
    s.contains(['$', '`', '\'', '"', '\\', ';', '&', '|', '<', '>', '(', ')', '{', '}', '#', '\n', '\r', '\t'])
}

/// Git config keys that can redirect a push, or that the guard does not model.
const PUSH_CONFIG: &str = concat!(
    r"^(push\.|remote\.pushdefault$|remote\..*\.(push|mirror)",
    r"|branch\..*\.pushremote$|url\..*\.(push)?insteadof$|submodule\.recurse$",
    r"|core\.sshcommand$|credential\..*helper$|remote\..*\.(vcs|receivepack)$",
    r"|protocol\.ext\.allow$)",
);

/// The entries of that config the guard accepts. `entry` is `key\nvalue` as `git config -z`
/// prints it (no `\n` for a valueless key), so a value cannot pose as part of a key.
fn modeled(entry: &str) -> bool {
    let lower = entry.to_ascii_lowercase();
    let value_in = |key: &str, values: &[&str]| lower.strip_prefix(key).is_some_and(|v| values.contains(&v));
    value_in("push.default\n", &["simple", "current", "upstream"])
        // Any git boolean, including the valueless form.
        || lower == "push.autosetupremote"
        || value_in("push.autosetupremote\n", &["true", "false", "yes", "no", "on", "off", "1", "0"])
        || value_in("credential.helper\n", &["osxkeychain", "manager", "manager-core", "libsecret", "wincred", "cache", "store"])
        || is_gh_credential_helper(entry)
}

/// What `gh auth setup-git` writes, URL-scoped (`credential.<url>.helper`): the empty reset
/// line, or `!<gh by absolute path> auth git-credential` with no shell metacharacter in the
/// path (git runs the value through a shell). Case-sensitive.
fn is_gh_credential_helper(entry: &str) -> bool {
    let Some((key, value)) = entry.split_once('\n') else { return false };
    let url = key.strip_prefix("credential.").and_then(|k| k.strip_suffix(".helper"));
    if url.is_none_or(str::is_empty) {
        return false;
    }
    if value.is_empty() {
        return true;
    }
    let path = value.strip_prefix('!').and_then(|v| v.strip_suffix(" auth git-credential"));
    path.and_then(|p| p.strip_prefix('/')).is_some_and(|p| {
        let plain = |s: &str| !s.is_empty() && s.chars().all(|c| js::is_word(c) || ".+@-".contains(c));
        p.split('/').all(plain) && matches!(p.rsplit('/').next(), Some("gh" | ".gh-wrapped"))
    })
}

/// Run git in `cwd`: (exit status, trimmed stdout); status -1 when git cannot run, was
/// killed, or its output overflows.
pub(crate) fn git_run(cwd: &str, args: &[&str]) -> (i32, String) {
    let out = Command::new("git").args(args).current_dir(cwd).stdin(Stdio::null()).stderr(Stdio::null()).output();
    match out {
        Ok(o) if o.stdout.len() <= 64 << 20 => {
            (o.status.code().unwrap_or(-1), js::trim(&String::from_utf8_lossy(&o.stdout)).to_string())
        }
        _ => (-1, String::new()),
    }
}

/// Kit scripts a worker may run, with exactly these arguments (doc-hygiene may add the
/// worktree path). `<worktree>` is not a literal: it is the worker's own worktree
/// ([`Guard::own_worktree_arg`]). `migrate-layout.sh` rewrites that worktree; the others
/// are read-only. doc-hygiene and foam-board stay an exact `{kit}/{path}` string match.
const KIT_FORMS: [(&str, &str); 7] = [
    ("skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh", "--check"),
    ("skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh", "--report"),
    ("skills/core/cda-kanban/scripts/foam-board.sh", "list-ready"),
    ("skills/core/cda-kanban/scripts/foam-board.sh", "list-ready --json"),
    ("skills/core/cda-kanban/scripts/foam-board.sh", "reconcile"),
    ("skills/core/cda-foam/scripts/migrate-layout.sh", "<worktree>"),
    ("skills/core/cda-foam/scripts/migrate-layout.sh", "<worktree> --dry-run"),
];

const MIGRATE_SCRIPT: &str = "skills/core/cda-foam/scripts/migrate-layout.sh";
const MIGRATE_FORM: &str = "bash <kit>/skills/core/cda-foam/scripts/migrate-layout.sh <worktree> [--dry-run]";

const TOOL_FORM: &str = "run repo tooling as one plain line, no pipe/redirect/$/quotes: cargo …, \
make|just …, npm|pnpm run …, node <file>, bash|sh|./|scripts/<script> …, optionally \
behind mise exec -- or nix develop [.#<attr>] -c";

/// Flake maintenance (nix-beam bumps) on the worktree flake: no run/shell/profile/copy, no
/// --override-input / --commit-lock-file / --option, no remote flake ref.
const NIX_FORM: &str = "nix flake update <input> | nix flake lock --update-input <input> | \
nix build .#<attr> [--no-link] [-L] [--dry-run] | nix eval .#<attr> [--raw|--json] \
[--apply builtins.length|builtins.attrNames] | nix flake metadata|show [<ref listed in flake_refs>] \
--no-update-lock-file --no-allow-import-from-derivation [--json] | nix flake check, one plain line \
from the worktree";

/// `^[A-Za-z_][\w-]*$`
fn is_nix_input(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && s.chars().all(|c| js::is_word(c) || c == '-')
}

/// `^\.#\w[\w.+-]*$`: the only word that may hold a `#`.
fn is_nix_attr(s: &str) -> bool {
    s.strip_prefix(".#")
        .is_some_and(|a| a.starts_with(js::is_word) && a.chars().all(|c| js::is_word(c) || ".+-".contains(c)))
}

/// mise outside `exec --`: read-only registry queries anywhere, and `mise install` from the
/// worktree (the tools its mise.toml pins, or named registry tools, into mise's own data
/// dir). Words are plain tool names / versions: no flag, backend (`npm:`, `ubi:`) or path.
const MISE_FORM: &str = "mise ls-remote <tool> [<prefix>] | mise registry [<tool>] | \
mise install [<tool>[@<version>] …] (from the worktree), one plain line";

fn is_mise_word(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.chars().all(|c| js::is_word(c) || ".@+-".contains(c))
}

/// npm / pnpm subcommands a worker may run (no exec/dlx: they run any package).
fn npm_subs(cmd: &str) -> Option<&'static [&'static str]> {
    match cmd {
        "npm" => Some(&["run", "test", "ci", "install"]),
        "pnpm" => Some(&["install", "run", "test", "build", "lint", "typecheck"]),
        _ => None,
    }
}

/// Simple commands (argv lists) of `t` when it is only literal words: unquoted
/// `[\w./:@%+,=-]`, `'…'`, and `"…"` without `$`, backtick or a live `\`, joined by
/// spaces, `;`, `&&`, `||` or `|`. bash runs exactly these argvs. `None` for any other line.
pub fn literal_commands(t: &str) -> Option<Vec<Vec<String>>> {
    let mut cmds: Vec<Vec<String>> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut rest = t;
    while let Some(c) = rest.chars().next() {
        let op = ["&&", "||", ";", "|"].into_iter().find(|op| rest.starts_with(op));
        if c == ' ' || op.is_some() {
            if let Some(w) = word.take() {
                cmds.last_mut()?.push(w);
            }
            if op.is_some() {
                if cmds.last()?.is_empty() {
                    return None;
                }
                cmds.push(Vec::new());
            }
            rest = &rest[op.map_or(1, str::len)..];
        } else if c == '\'' || c == '"' {
            let (s, after) = rest[1..].split_once(c)?;
            if c == '"' && (s.contains(['$', '`']) || has_live_backslash(s)) {
                return None;
            }
            word.get_or_insert_with(String::new).push_str(s);
            rest = after;
        } else if js::is_word(c) || "./:@%+,=-".contains(c) {
            word.get_or_insert_with(String::new).push(c);
            rest = &rest[1..];
        } else {
            return None;
        }
    }
    if let Some(w) = word {
        cmds.last_mut()?.push(w);
    }
    (!cmds.last()?.is_empty()).then_some(cmds)
}

/// A `\` that means something inside double quotes: before `$`, backtick, `"`, `\`, a
/// newline, or at the end.
fn has_live_backslash(s: &str) -> bool {
    js::find_all(s, "\\").any(|i| matches!(s.as_bytes().get(i + 1), None | Some(b'$' | b'`' | b'"' | b'\\' | b'\n')))
}

/// Commands the literal fast path accepts: they read or report and start no other program
/// in these forms (rg --pre/--hostname-bin, find -exec/-delete/-fprint, sed scripts other
/// than `Np`, git --output do); gh commands are checked by [`Guard::gh_reason`] first.
const READ_ONLY: [&str; 8] = ["cat", "grep", "head", "jq", "ls", "shellcheck", "tail", "wc"];
const GIT_SAFE: [&str; 13] = [
    "add", "commit", "diff", "log", "ls-files", "ls-tree", "merge-base", "mv", "restore", "rev-parse", "rm", "show",
    "status",
];
const FIND_RUNS: [&str; 9] =
    ["-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls"];

pub fn literal_safe(w: &[String]) -> bool {
    let Some((cmd, a)) = w.split_first() else { return false };
    let first = a.first().map(String::as_str).unwrap_or("");
    match cmd.as_str() {
        c if READ_ONLY.contains(&c) => true,
        "rg" => !a.iter().any(|x| is_flag(x, "--pre") || is_flag(x, "--hostname-bin")),
        "find" => !a.iter().any(|x| FIND_RUNS.contains(&x.as_str())),
        "sed" => {
            first == "-n"
                && a.get(1).is_some_and(|s| is_sed_print(s))
                && a.iter().skip(2).all(|x| !x.starts_with('-'))
        }
        "git" => {
            (GIT_SAFE.contains(&first) && !a.iter().any(|x| x.starts_with("--out") || is_flag(x, "--ou")))
                || git_reads::accepted(a)
        }
        "cdamux" => {
            first == "msg"
                || (first == "state" && a.get(1).is_some_and(|s| s == "get"))
                || (first == "worker" && a.get(1).is_some_and(|s| s == "ls") && a.iter().skip(2).all(|x| x == "--all"))
        }
        // Bare only: a tmux format (`-F`, `-f`) runs `#(cmd)`, `-L` / `-S` reach another server.
        "tmux" => a.len() == 1 && (first == "ls" || first == "list-sessions"),
        c => is_gh(c), // gh_reason judges it
    }
}

/// A [`literal_safe`] command that writes nothing and runs no other program, so a word in
/// its arguments names nothing it does. `find`, `sed` and `gh` keep the text rules.
fn is_pure_reader(w: &[String]) -> bool {
    literal_safe(w)
        && match w[0].as_str() {
            "git" => !w.get(1).is_some_and(|s| ["add", "commit", "mv", "restore", "rm"].contains(&s.as_str())),
            "find" | "sed" => false,
            c => !is_gh(c),
        }
}

/// `git -C …` / `git --no-optional-locks …`: a sibling read, or refused.
fn is_git_elsewhere(w: &[String]) -> bool {
    matches!(w, [git, first, ..] if git == "git" && (first == "-C" || first == "--no-optional-locks"))
}

/// `^<flag>(=|$)`
fn is_flag(word: &str, flag: &str) -> bool {
    word.strip_prefix(flag).is_some_and(|r| r.is_empty() || r.starts_with('='))
}

/// `^(\d+|\$)(,(\d+|\$))?p$`
fn is_sed_print(s: &str) -> bool {
    let addr = |a: &str| a == "$" || is_number(a);
    s.strip_suffix('p').is_some_and(|r| match r.split_once(',') {
        Some((from, to)) => addr(from) && addr(to),
        None => addr(r),
    })
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_gh(x: &str) -> bool {
    x == "gh" || x.ends_with("/gh")
}

/// `gh api` arguments that send a write: a field or input (POST by default) or a method
/// other than GET. Short flags are read as pflag clusters (`-iXPOST`, `-ftitle=x`); every
/// word is checked, so a value that looks like a flag only refuses more.
fn gh_api_write(a: &[&str]) -> bool {
    a.iter().enumerate().any(|(i, x)| {
        let lower = x.to_ascii_lowercase();
        if ["--field", "--raw-field", "--input", "--hostname"].iter().any(|f| is_flag(&lower, f))
            || lower.contains("x-http-method-override")
        {
            return true;
        }
        let next = || a.get(i + 1).map(|s| s.to_string());
        // Outer None: no method named. Inner None: -X with nothing after it.
        let mut method: Option<Option<String>> = None;
        if is_flag(x, "--method") {
            method = Some(x.strip_prefix("--method=").map(str::to_string).or_else(next));
        }
        if method.is_none() && x.len() > 1 && x.starts_with('-') && !x.starts_with("--") {
            for (j, c) in x.char_indices().skip(1) {
                match c {
                    'f' | 'F' => return true,
                    'X' => {
                        let v = &x[j + 1..];
                        let v = v.strip_prefix('=').unwrap_or(v);
                        method = Some(if v.is_empty() { next() } else { Some(v.to_string()) });
                        break;
                    }
                    'H' | 'p' | 'q' | 't' => break, // the rest is that flag's value
                    _ => {}
                }
            }
        }
        method.is_some_and(|m| !m.is_some_and(|m| m.eq_ignore_ascii_case("GET")))
    })
}

/// gh is an allowlist: these subcommands (after an optional -R/--repo), `gh
/// search|help|version` and a read-only `gh api`. Aliases (`gh alias import` can map `up`
/// to `release upload`, `!` aliases run a shell), extensions and every other subcommand
/// are refused.
const GH_ALLOW: [&str; 22] = [
    "pr view", "pr create", "pr checks", "pr list", "pr diff", "pr status", "pr comment", "pr edit",
    "pr checkout", "issue view", "issue list", "issue comment", "issue create", "repo view",
    "release view", "release list", "release download", "run view", "run list", "run watch",
    "run download", "auth status",
];
const GH_FREE: [&str; 4] = ["search", "help", "version", "--version"];

const COMMENT_FLAGS: &str = "attach:a b:body:v F:body-file:s e:editor:b w:web:b";

/// Writes: only from a literal fast-path line, on the worktree's own repo (no -R/--repo),
/// with known flags only and files of the worktree (no exfiltration through --body-file /
/// --attach). Flags per write, from gh 2.104 help, `[<short>:]<long>:<kind>`: v takes a
/// value, f a file it posts, s a --body-file (a worktree or scratch file), a an --attach
/// `<file>[#alt]`, b a boolean. Any other flag is refused (fail closed: --worktree, --parent, --blocked-by, --delete-last, pr create
/// --template …).
fn gh_write_flags(command: &str) -> Option<&'static str> {
    Some(match command {
        "pr create" => {
            "a:assignee:v attach:a B:base:v b:body:v F:body-file:s d:draft:b dry-run:b \
             e:editor:b f:fill:b fill-first:b fill-verbose:b H:head:v l:label:v m:milestone:v \
             no-maintainer-edit:b p:project:v recover:f r:reviewer:v t:title:v w:web:b"
        }
        "pr comment" | "issue comment" => COMMENT_FLAGS,
        "pr edit" => {
            "add-assignee:v add-label:v add-project:v add-reviewer:v attach:a B:base:v \
             b:body:v F:body-file:s m:milestone:v remove-assignee:v remove-label:v remove-milestone:b \
             remove-project:v remove-reviewer:v t:title:v"
        }
        "pr checkout" => "b:branch:v detach:b recurse-submodules:b",
        "issue create" => {
            "a:assignee:v attach:a b:body:v F:body-file:s e:editor:b l:label:v \
             m:milestone:v p:project:v recover:f T:template:v t:title:v type:v w:web:b"
        }
        _ => return None,
    })
}

/// `(flag, kind)` pairs of a spec, in order, plus `--help`.
fn flag_table(spec: &str) -> Vec<(String, char)> {
    spec.split_whitespace()
        .chain(["help:b"])
        .flat_map(|f| {
            let mut names: Vec<&str> = f.split(':').collect();
            let kind = names.pop().and_then(|k| k.chars().next()).unwrap_or('b');
            names.into_iter().map(move |n| (format!("{}{n}", if n.len() == 1 { "-" } else { "--" }), kind))
        })
        .collect()
}

/// A gh write argv read like pflag: its targets and the files it posts.
#[derive(Default)]
struct WriteArgs<'a> {
    targets: Vec<&'a str>,
    files: Vec<&'a str>,
    bodies: Vec<&'a str>,
    attach: Vec<&'a str>,
}

/// `Err` holds the first flag outside `table`. A value flag takes the next word whatever it
/// is (`--title -t 305` targets 305); in a short cluster the first value letter (or `=`)
/// takes the rest of the word (`-tF` is title "F"); words after `--` are positional.
fn gh_write_args<'a>(rest: &[&'a str], table: &[(String, char)]) -> Result<WriteArgs<'a>, String> {
    let kind_of = |f: &str| table.iter().find(|(n, _)| n == f).map(|(_, k)| *k);
    let mut out = WriteArgs::default();
    let mut i = 0;
    while i < rest.len() {
        let x = rest[i];
        i += 1;
        if x == "--" {
            out.targets.extend(&rest[i..]);
            break;
        }
        if x == "-" || !x.starts_with('-') {
            out.targets.push(x);
            continue;
        }
        let mut flags: Vec<(String, Option<&'a str>)> = Vec::new(); // (flag, inline value)
        if x.starts_with("--") {
            match x.split_once('=') {
                Some((f, v)) => flags.push((f.to_string(), Some(v))),
                None => flags.push((x.to_string(), None)),
            }
        } else {
            for (j, c) in x.char_indices().skip(1) {
                let f = format!("-{c}");
                let tail = &x[j + c.len_utf8()..];
                if kind_of(&f) == Some('b') && !tail.starts_with('=') {
                    flags.push((f, None));
                } else {
                    let v = (!tail.is_empty()).then(|| tail.strip_prefix('=').unwrap_or(tail));
                    flags.push((f, v));
                    break;
                }
            }
        }
        for (f, inline) in flags {
            let Some(kind) = kind_of(&f) else { return Err(f) };
            if kind == 'b' {
                continue;
            }
            let v = inline.unwrap_or_else(|| {
                let next = rest.get(i).copied().unwrap_or("");
                i += 1;
                next
            });
            // --attach '<file>#<alt>': one `#` at most, so the file part is unambiguous;
            // the whole value is kept too (gh uploads it as is when that path exists).
            if kind == 'a' {
                let parts: Vec<&str> = v.split('#').collect();
                out.files.push(if parts.len() > 2 { "" } else { parts[0] });
                out.attach.push(v);
            }
            if kind == 'f' {
                out.files.push(v);
            }
            if kind == 's' {
                out.bodies.push(v);
            }
        }
    }
    Ok(out)
}

/// Programs that run another command. A worker needs none of them (`mise exec --` and `nix
/// develop -c` are judged by [`Guard::tool_reason`]), so any of them as a command name
/// refuses the line.
const WRAPPERS: [&str; 27] = [
    "builtin", "caffeinate", "chrt", "command", "doas", "env", "eval", "exec", "ionice", "nice",
    "nohup", "parallel", "script", "setsid", "stdbuf", "sudo", "taskset", "time", "timeout",
    "unbuffer", "watch", "xargs", "export", "declare", "typeset", "readonly", "alias",
];
const KEYWORDS: [&str; 8] = ["!", "if", "then", "else", "elif", "do", "while", "until"];
/// The only variables a line may set (RUSTC_WRAPPER, PATH, GIT_*, GH_* … would pick the
/// program).
const ENV_OK: [&str; 2] = ["UPDATE_GOLDEN", "CDAMUX_UPDATE_SNAPSHOTS"];

/// `^(python[\d.]*|perl|ruby|php|lua|osascript)$`
fn is_interpreter(cmd: &str) -> bool {
    cmd.strip_prefix("python").is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        || ["perl", "ruby", "php", "lua", "osascript"].contains(&cmd)
}

/// `^[A-Za-z_]\w*=`
fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.chars().all(js::is_word)
    })
}

/// Why a segment of `flat` (split on shell operators; quotes only split more) is refused:
/// a VAR=value other than [`ENV_OK`], a wrapper or variable builtin as the command, or
/// cargo --config / -Z (a runner or linker runs any program). `None` when none.
fn segment_reason(flat: &str) -> Option<String> {
    for seg in js::split_runs(flat, |c| ";&|(){}\n".contains(c)) {
        let w = js::split_runs(js::trim(seg), js::is_space);
        let mut i = 0;
        while i < w.len() && (KEYWORDS.contains(&w[i]) || is_assignment(w[i])) {
            let name = w[i].split('=').next().unwrap_or("");
            if !KEYWORDS.contains(&w[i]) && !ENV_OK.contains(&name) {
                return Some(format!("{name}= is not allowed (only {})", ENV_OK.join(", ")));
            }
            i += 1;
        }
        let cmd = w.get(i).copied().unwrap_or("").rsplit('/').next().unwrap_or("");
        if WRAPPERS.contains(&cmd) {
            return Some(format!("{cmd} runs another command or sets variables and is not allowed"));
        }
        if cmd == "cargo" && w.iter().any(|x| is_flag(x, "--config") || x.starts_with("-Z")) {
            return Some("cargo --config / -Z are not allowed (a runner or linker runs any program)".into());
        }
        let next = w.get(i + 1).copied().unwrap_or("");
        if is_interpreter(cmd) && w.iter().skip(i + 1).any(|x| js::short_cluster_has(x, "ceE")) {
            return Some(format!("{cmd} -c / -e runs inline code"));
        }
        if ["awk", "gawk", "mawk", "nawk", "sed", "gsed"].contains(&cmd) {
            return Some(format!("{cmd} can run commands (system, e, w); only sed -n <N[,M]>p runs"));
        }
        if ["npx", "pnpx", "bunx"].contains(&cmd)
            || (["npm", "pnpm", "yarn", "bun"].contains(&cmd) && ["exec", "dlx", "x"].contains(&next))
        {
            return Some(format!("{cmd} {next} runs any package"));
        }
        if cmd == "git" && next.starts_with('-') && !["--version", "--help", "--no-pager", "-P"].contains(&next) {
            return Some(format!(
                "git global options (-c, -C, --exec-path, --git-dir …) are not allowed; {}",
                git_reads::SIBLING_FORM
            ));
        }
    }
    None
}

/// `/\bremote\b[^;&|\n]*\b(add|set-url|…)\b/`
fn rewrites_remote(flat: &str) -> bool {
    const SUBS: [&str; 7] = ["add", "set-url", "rename", "remove", "rm", "set-head", "set-branches"];
    js::find_all(flat, "remote")
        .filter(|&i| js::boundary(flat, i) && js::boundary(flat, i + 6))
        .any(|i| {
            let from = i + 6;
            let to = flat[from..].find([';', '&', '|', '\n']).map_or(flat.len(), |n| from + n);
            SUBS.iter().any(|sub| {
                js::find_all(flat, sub)
                    .any(|j| j >= from && j <= to && js::boundary(flat, j) && js::boundary(flat, j + sub.len()))
            })
        })
}

/// `/\bconfig\b.*\b(remote\.|url\.|branch\.\S*\.(remote|pushremote)\b)/i`
fn configures_remote(flat: &str) -> bool {
    let s = flat.to_ascii_lowercase();
    let found = js::find_all(&s, "config")
        .filter(|&i| js::boundary(&s, i) && js::boundary(&s, i + 6))
        .any(|i| {
            let from = i + 6;
            let to = s[from..].find(js::is_line_end).map_or(s.len(), |n| from + n);
            let starts = |needle: &'static str| {
                js::find_all(&s, needle).filter(|&j| j >= from && j <= to && js::boundary(&s, j)).collect::<Vec<_>>()
            };
            if !starts("remote.").is_empty() || !starts("url.").is_empty() {
                return true;
            }
            starts("branch.").into_iter().any(|j| {
                let name = j + "branch.".len();
                let end = s[name..].find(js::is_space).map_or(s.len(), |n| name + n);
                [".remote", ".pushremote"].iter().any(|key| {
                    js::find_all(&s, key).any(|k| k >= name && k + key.len() <= end && js::boundary(&s, k + key.len()))
                })
            })
        });
    found
}

/// A segment of `flat` that starts with `git apply` (git possibly by path):
/// `^\s*(\S*\/)?git\s+apply(\s|$)`.
fn runs_git_apply(flat: &str) -> bool {
    js::split_runs(flat, |c| ";&|(){}\n".contains(c)).into_iter().any(|seg| {
        let mut w = seg.split(js::is_space).filter(|w| !w.is_empty());
        w.next().is_some_and(|g| g == "git" || g.ends_with("/git")) && w.next() == Some("apply")
    })
}

/// `/(^|\s)-(exec|execdir|ok|okdir)(\s|$)/`
fn has_find_exec(flat: &str) -> bool {
    flat.split(js::is_space).any(|w| ["-exec", "-execdir", "-ok", "-okdir"].contains(&w))
}

/// Whether a word of `flat` following white space starts with one of `flags` and is then
/// over, or goes on with `=`: `/\s<flag>(=|\s|$)/`.
fn has_spaced_flag(flat: &str, flags: &[&str]) -> bool {
    flat.split(js::is_space).skip(1).any(|w| flags.iter().any(|f| is_flag(w, f)))
}

/// A shell, a runner, node or `source` anywhere, or a `./` / `scripts/` path or `.` at a
/// command start.
fn mentions_runner(flat: &str, t: &str) -> bool {
    const RUNNERS: [&str; 9] = ["bash", "sh", "zsh", "dash", "ksh", "node", "mise", "nix", "source"];
    let word = RUNNERS.iter().any(|r| {
        js::find_all(flat, r).any(|i| {
            let before = flat[..i].chars().next_back();
            !before.is_some_and(|c| js::is_word(c) || c == '.' || c == '-') && js::boundary(flat, i + r.len())
        })
    });
    let at_start = |s: &str| {
        s.starts_with("./")
            || s.starts_with("../")
            || s.starts_with("scripts/")
            || s.strip_prefix('.').is_some_and(|r| r.is_empty() || r.starts_with(js::is_space))
    };
    word || at_start(t)
        || t.char_indices()
            .filter(|(_, c)| ";&|(){}\n`".contains(*c))
            .any(|(i, _)| at_start(t[i + 1..].trim_start_matches(js::is_space)))
}

const RTK_FORM: &str = "rtk runs only as one plain command that starts with rtk (no pipe, redirect or $)";

/// Claude's built-in read-only commands an rtk form may use without an allow rule.
fn is_reader(w: &[String]) -> bool {
    let sub = w.get(1).map(String::as_str).unwrap_or("");
    literal_safe(w)
        && match w[0].as_str() {
            "cat" | "grep" | "head" | "ls" | "tail" | "wc" => true,
            "git" => ["status", "log", "diff", "show", "rev-parse", "ls-files", "merge-base"].contains(&sub),
            _ => false,
        }
}

/// `w` as a line bash reads back as the same words; `None` when a word cannot be quoted.
fn quoted(w: &[String]) -> Option<String> {
    let word = |s: &String| {
        if !s.is_empty() && s.chars().all(|c| js::is_word(c) || "./:@%+,=-".contains(c)) {
            Some(s.clone())
        } else if !s.contains('\'') {
            Some(format!("'{s}'"))
        } else {
            (!s.contains(['"', '$', '`', '\\'])).then(|| format!("\"{s}\""))
        }
    };
    Some(w.iter().map(word).collect::<Option<Vec<_>>>()?.join(" "))
}

/// One worker's boundary: its branch, the repo default branch, its worktree and the kit.
pub struct Guard {
    own: String,
    default: String,
    worktree: String,
    kit: String,
    /// Real path of the worktree; empty when unknown: no script may run.
    root: String,
    /// Command prefixes the user opted this project into; cdamux validates them.
    opt_ins: Vec<String>,
    /// `$CDAMUX_HOME` as the renderer saw it; empty when unknown.
    cdamux_home: String,
    /// Remote flake refs the user listed for this project (`--flake-ref=`).
    flake_refs: Vec<String>,
    /// A planner worker (`cdamux worker spawn --planner`): may run `gh issue create`.
    issue_create: bool,
    /// The rendered worker settings (`--settings=`); empty: rtk is off.
    settings: String,
}

impl Guard {
    /// From `<own> <default> <worktree> <kit> [--cdamux-home=<dir>] [--issue-create]
    /// [--allow=<prefix>]… [--flake-ref=<ref>]…`; a missing one is empty. Other extra arguments (the Codex guard
    /// has its own) are ignored.
    pub fn new(args: &[String]) -> Self {
        let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
        let worktree = arg(2);
        let root = Some(&worktree).filter(|w| !w.is_empty()).and_then(|w| js::realpath(w)).unwrap_or_default();
        let extra = args.get(4..).unwrap_or_default();
        let opt_ins = extra
            .iter()
            .filter_map(|a| a.strip_prefix("--allow="))
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect();
        let flake_refs = extra.iter().filter_map(|a| a.strip_prefix("--flake-ref=")).map(str::to_string).collect();
        let cdamux_home = extra.iter().find_map(|a| a.strip_prefix("--cdamux-home=")).unwrap_or("").to_string();
        let issue_create = extra.iter().any(|a| a == "--issue-create");
        let settings = extra.iter().find_map(|a| a.strip_prefix("--settings=")).unwrap_or("").to_string();
        Guard { own: arg(0), default: arg(1), worktree, kit: arg(3), root, opt_ins, cdamux_home, flake_refs, issue_create, settings }
    }

    /// `foam-board.sh` by absolute path, `~/` or bare name: one plain line, with or without a
    /// leading `bash`, in a listed form ([`BOARD_FORM`]), naming the kit's own script (links
    /// resolved), from the worktree's own repo. The read-only [`KIT_FORMS`] behind `bash`
    /// stay as they were.
    fn board_reason(&self, t: &str, cwd: &str) -> Option<String> {
        let words = js::split_runs(t, |c| c == ' ');
        let (shell, w) = match words.split_first() {
            Some((&("bash" | "sh"), rest)) => (true, rest),
            _ => (false, &words[..]),
        };
        let Some((&script, args)) = w.split_first() else { return Some(BOARD_FORM.into()) };
        let bare = !shell && script == "foam-board.sh";
        if has_meta(t) || !(bare || is_board_path(script)) {
            return Some(BOARD_FORM.into());
        }
        if shell && self.kit_form(w, cwd) {
            return None;
        }
        let listed = match args {
            ["list-ready"] | ["list-ready", "--json"] | ["reconcile"] => true,
            ["path" | "claim", id] => is_card_id(id),
            ["set-status", id, status] => is_card_id(id) && BOARD_STATUS.contains(status),
            _ => false,
        };
        if !listed || words.first() == Some(&"sh") {
            return Some(BOARD_FORM.into());
        }
        if !bare && !self.is_kit_board(script) {
            return Some(format!("{script} is not the kit's foam-board.sh"));
        }
        (!self.own_repo(cwd)).then(|| "foam-board.sh runs only from inside the worktree's own repo".into())
    }

    /// Whether `script` (a leading `~/` is `$HOME`) resolves to the kit's board script.
    fn is_kit_board(&self, script: &str) -> bool {
        if self.kit.is_empty() || script.split('/').any(|s| s == "..") {
            return false;
        }
        let path = match script.strip_prefix("~/") {
            Some(rest) => format!("{}/{rest}", std::env::var("HOME").unwrap_or_default()),
            None => script.to_string(),
        };
        let real = std::fs::canonicalize(path).ok();
        real.is_some() && real == std::fs::canonicalize(format!("{}/{BOARD_SCRIPT}", self.kit)).ok()
    }

    /// `rm [-f] <file>…` as one plain line from the worktree's own repo, every target
    /// accepted by [`Guard::rm_target_reason`].
    fn rm_reason(&self, t: &str, cwd: &str) -> Option<String> {
        let w: Vec<&str> = t.split(' ').filter(|w| !w.is_empty()).collect();
        let Some((&"rm", rest)) = w.split_first() else { return Some(RM_FORM.into()) };
        let files = match rest {
            ["-f", files @ ..] => files,
            files => files,
        };
        // A character list: no glob, `~` or other expansion of any shell (zsh `=cmd`).
        let literal = |f: &&str| !f.starts_with(['-', '=']) && f.chars().all(|c| js::is_word(c) || "./@+,:%=-".contains(c));
        if files.is_empty() || !files.iter().all(literal) {
            return Some(RM_FORM.into());
        }
        if !self.own_repo(cwd) {
            return Some("rm runs only from inside the worktree's own repo".into());
        }
        files.iter().find_map(|f| self.rm_target_reason(f, cwd))
    }

    /// Why `rm` may not remove `p`: it must be a file or a link (not followed) whose
    /// directory resolves inside the worktree's own repo, not under `.git`, and unknown to
    /// git (any letter case: macOS file names ignore it).
    fn rm_target_reason(&self, p: &str, cwd: &str) -> Option<String> {
        let no = |why: &str| Some(format!("rm {p}: {why}"));
        if p.ends_with('/') || p.split('/').any(|s| s == "..") {
            return no("name the file itself, with no .. or trailing slash");
        }
        let full = Path::new(cwd).join(p);
        if !std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file() || m.file_type().is_symlink()) {
            return no("not a file");
        }
        let (Some(parent), Some(name)) = (full.parent(), full.file_name().and_then(|n| n.to_str())) else {
            return no("not a file");
        };
        let Ok(parent) = parent.canonicalize() else { return no("not a file") };
        let Ok(inside) = parent.strip_prefix(&self.root) else { return no("outside the worktree") };
        if self.root.is_empty() || inside.join(name).components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")) {
            return no("under .git");
        }
        let dir = parent.to_string_lossy();
        if !self.own_repo(&dir) {
            return no("in another repository");
        }
        // Exit 1: git knows no such path. Anything else (0, or an error) refuses.
        let spec = format!(":(icase){name}");
        if git_run(&dir, &["ls-files", "--error-unmatch", "--", &spec]).0 != 1 {
            return no("tracked by git (use git rm)");
        }
        None
    }

    /// A `--body-file` outside the worktree: a regular file with one hard link whose real
    /// path is under /tmp or the cdamux home, outside [`CDAMUX_PRIVATE`]. No `..`.
    fn scratch_file(&self, p: &str, cwd: &str) -> bool {
        if p.starts_with('-') || p.split('/').any(|s| s == "..") {
            return false;
        }
        let Ok(real) = Path::new(cwd).join(p).canonicalize() else { return false };
        if !std::fs::metadata(&real).is_ok_and(|m| m.is_file() && m.nlink() == 1) {
            return false;
        }
        let home = Some(&self.cdamux_home).filter(|h| !h.is_empty()).and_then(|h| std::fs::canonicalize(h).ok());
        // The cdamux home first: it may itself lie under /tmp.
        match home.as_ref().and_then(|h| real.strip_prefix(h).ok()) {
            Some(inside) => inside
                .components()
                .next()
                .is_some_and(|c| !CDAMUX_PRIVATE.iter().any(|d| c.as_os_str().eq_ignore_ascii_case(d))),
            None => Path::new("/tmp").canonicalize().is_ok_and(|tmp| real.starts_with(tmp)),
        }
    }

    /// `git apply` writes whatever files the patch names under cwd, even outside a
    /// repository: only a plain line run inside the worktree's own repo, never
    /// --unsafe-paths (git accepts any unambiguous abbreviation, `--uns…`, and the shell
    /// expands a glob into it).
    fn apply_reason(&self, t: &str, cwd: &str) -> Option<String> {
        let w = js::split_runs(t, |c| c == ' ');
        if has_meta(t) || t.contains(['*', '?', '[']) || w.first() != Some(&"git") || w.get(1) != Some(&"apply") {
            return Some("run git apply as one plain line from the worktree: git apply <patch file>".into());
        }
        if w.iter().any(|a| a.starts_with("--uns")) {
            return Some("git apply --unsafe-paths is not allowed".into());
        }
        (!self.own_repo(cwd)).then(|| "git apply runs only from inside the worktree's own repo".into())
    }

    /// One plain command that starts with an opted-in prefix, word for word.
    fn opted_in(&self, t: &str) -> bool {
        if has_meta(t) {
            return false;
        }
        let line = format!("{} ", js::split_runs(t, |c| c == ' ').join(" "));
        self.opt_ins.iter().any(|p| line.starts_with(&format!("{p} ")))
    }

    pub fn in_root(&self, real: &str) -> bool {
        !self.root.is_empty()
            && real.strip_prefix(&self.root).is_some_and(|r| r.is_empty() || r.starts_with('/'))
    }

    /// Why the command text is refused, or `None`.
    pub fn reason(&self, cmd: &str, cwd: &str) -> Option<String> {
        let t = js::trim(cmd);
        let flat: String = t.chars().filter(|c| !matches!(c, '\'' | '"' | '\\')).collect(); // pu''sh, p"u"sh, pu\sh
        let lower = flat.to_ascii_lowercase();
        let cmds = literal_commands(t);
        if let Some(c) = &cmds {
            if c.iter().all(|w| is_pure_reader(w)) {
                return None;
            }
            if let [w] = c.as_slice() {
                if let Some(verdict) = self.closed_read(w, cwd) {
                    return verdict;
                }
            }
        }
        let git = js::has_word(&lower, "git");
        if git && ["alias.", "--config-env", "includepath", "include.path", "includeif"].iter().any(|n| lower.contains(n)) {
            return Some("git aliases, --config-env and config includes are not allowed".into());
        }
        // A rewritten remote aims own-repo gh writes and `git push origin` at another repo
        // (the subcommand may follow options: `git remote -v set-url …`).
        if git && (rewrites_remote(&flat) || configures_remote(&flat)) {
            return Some(
                "git remote add|set-url|rename|remove and git config remote.* / url.* / \
                 branch.*.remote|pushRemote are not allowed"
                    .into(),
            );
        }
        if ["push", "send-pack", "receive-pack"].iter().any(|n| lower.contains(n)) {
            return self.push_reason(t, cwd);
        }
        if let Some(why) = self.form_reason(&flat, cmds.as_deref(), cwd).filter(|_| !self.opted_in(t)) {
            return Some(why);
        }
        if command_words(&flat).iter().any(|(c, _)| fluffmind::is_cli(c)) {
            let Some(c) = &cmds else {
                return Some("run fluffmind as one plain literal line (text through --file <scratch file>)".into());
            };
            if let Some(why) = c.iter().filter(|w| fluffmind::is_cli(&w[0])).find_map(|w| fluffmind::cli_reason(&w[1..])) {
                return Some(why);
            }
        }
        if command_words(&flat).iter().any(|(c, _)| c.rsplit('/').next() == Some("rtk")) {
            match &cmds {
                Some(c) if c.len() == 1 && c[0][0] == "rtk" => return self.rtk_reason(&c[0], cwd),
                // `rtk` inside a quoted argument of a reader or git command.
                Some(c) if c.iter().all(|w| literal_safe(w)) => {}
                _ => return Some(RTK_FORM.into()),
            }
        }
        let precise = cmds.as_ref().filter(|c| c.iter().all(|w| literal_safe(w)));
        // `apply` is not a fast-path subcommand, so a precise line only mentions it.
        if precise.is_none() && runs_git_apply(&flat) {
            return self.apply_reason(t, cwd);
        }
        // Blunt refusals for any line off the literal fast path.
        if precise.is_none() && t.contains(['$', '`']) {
            return Some("$ and backticks run only on a literal read line".into());
        }
        let opted = self.opted_in(t);
        if precise.is_none() {
            // A literal line has exact argvs: a reader's quoted pattern is not split into
            // commands (`grep -E "a|KEY=" f | sort`).
            let judged = match &cmds {
                Some(c) => c.iter().filter(|w| !is_pure_reader(w)).map(|w| w.join(" ")).collect::<Vec<_>>().join("\n"),
                None => flat.clone(),
            };
            if let Some(why) = segment_reason(&judged).filter(|_| !opted) {
                return Some(why);
            }
            if has_find_exec(&judged) {
                return Some("find -exec / -execdir / -ok / -okdir are not allowed".into());
            }
        }
        // Every `gh` word starts a gh argv. Unless the line is fast-path commands only, it is
        // split on every character outside [\w./-] (`G=gh`, `xargs gh …`,
        // `runner=["gh","pr",…]`), so the words after a `gh` only refuse more.
        let argvs: Vec<Vec<&str>> = match precise {
            Some(c) => c.iter().map(|w| w.iter().map(String::as_str).collect()).collect(),
            None => vec![js::split_runs(&flat, |c| !(js::is_word(c) || "./-".contains(c)))],
        };
        for w in &argvs {
            let why = (0..w.len()).filter(|&i| is_gh(w[i])).find_map(|i| self.gh_reason(&w[i..], cwd, precise.is_some()));
            if why.is_some() {
                return why;
            }
        }
        if precise.is_some() || opted {
            return None;
        }
        let names = command_words(&flat);
        if names.iter().any(|(c, next)| {
            c == "foam-board.sh" || is_board_path(c) || ((c == "bash" || c == "sh") && is_board_path(next))
        }) {
            return self.board_reason(t, cwd);
        }
        // The template allows `rm *`: every other form is refused here.
        if names.iter().any(|(c, _)| c.rsplit('/').next() == Some("rm")) {
            return self.rm_reason(t, cwd);
        }
        if git && (t.contains(['$', '`', '*', '?', '[']) || js::has_word(&flat, "xargs") || js::has_word(&flat, "eval")) {
            return Some("git with $, backticks, globs, xargs or eval cannot be checked".into());
        }
        if js::has_word(&flat, "rg") && has_spaced_flag(&flat, &["--pre", "--hostname-bin"]) {
            return Some("rg --pre / --hostname-bin run a command".into());
        }
        // format-patch writes where -o (also inside -ko, -so/x) or format.outputDirectory says.
        let output = flat.split(js::is_space).skip(1).any(|w| w.starts_with("--out") || is_flag(w, "--ou"));
        if git && (output || js::has_word(&flat, "format-patch")) {
            return Some("git --output and git format-patch write files anywhere".into());
        }
        if mentions_runner(&flat, t) {
            let w = js::split_runs(t, |c| c == ' ');
            if w[0] == "nix" && w.get(1) != Some(&"develop") {
                return self.nix_reason(&w, cwd);
            }
            // `nix develop .#<attr> -c …`: the devShell attr is the only word that may hold a `#`.
            let attr = (w[0] == "nix" && w.get(2).is_some_and(|a| is_nix_attr(a))).then_some(2);
            if w.iter().enumerate().any(|(i, a)| Some(i) != attr && has_meta(a)) {
                return Some(TOOL_FORM.into());
            }
            return self.tool_reason(&w, cwd, false);
        }
        None
    }

    /// The verdict of a one-command line that is a sibling read or the compare read, whose
    /// paths and branch names may hold any word; `None` when it is neither.
    fn closed_read(&self, w: &[String], cwd: &str) -> Option<Option<String>> {
        if is_git_elsewhere(w) {
            return Some(match git_reads::sibling(&w[1..]) {
                None => Some(git_reads::SIBLING_FORM.into()),
                Some(_) if !self.own_repo(cwd) => Some("git -C runs only from inside the worktree's own repo".into()),
                Some(s) => git_reads::tree_reason(s.path, s.reads_tree, cwd),
            });
        }
        let argv: Vec<&str> = w.iter().map(String::as_str).collect();
        (argv.starts_with(&["gh", "api"]) && self.compare_reason(&argv, cwd).is_none()).then_some(None)
    }

    /// Why a command is not the accepted form of a read that has a prefix allow rule.
    fn form_reason(&self, flat: &str, cmds: Option<&[Vec<String>]>, cwd: &str) -> Option<String> {
        let form = |sub: &str| format!("git {sub} runs only as: {}", git_reads::form(sub));
        let Some(cmds) = cmds else {
            return command_words(flat)
                .iter()
                .find(|(c, next)| c == "git" && git_reads::MODELED.contains(&next.as_str()))
                .map(|(_, sub)| form(sub));
        };
        // Once outside, stays refused: a later relative `cd` starts from there.
        let mut left = false;
        for w in cmds {
            // As [`command_words`] does off the literal path: `if git …`, `VAR=1 git …`.
            let w = &w[w.iter().take_while(|x| KEYWORDS.contains(&x.as_str()) || is_assignment(x)).count()..];
            let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
            match word(0) {
                // A bare `cd` goes to $HOME.
                "cd" => {
                    let target = word(1);
                    left |= target.is_empty()
                        || !js::realpath(&js::resolve(cwd, target)).is_some_and(|r| self.in_root(&r));
                }
                "git" => {
                    if left {
                        return Some(format!(
                            "cd <path> && git … is a compound line judged against the wrong directory; {}",
                            git_reads::SIBLING_FORM
                        ));
                    }
                    // The global options [`segment_reason`] lets through come first.
                    let args = &w[1..];
                    let args = &args[args.iter().take_while(|x| *x == "--no-pager" || *x == "-P").count()..];
                    let sub = args.first().map(String::as_str).unwrap_or("");
                    if sub == "-C" || sub == "--no-optional-locks" {
                        return Some(git_reads::SIBLING_FORM.into());
                    }
                    if git_reads::MODELED.contains(&sub) && !git_reads::accepted(args) {
                        return Some(form(sub));
                    }
                }
                "tmux" if !literal_safe(w) => return Some("tmux runs only as: tmux ls | tmux list-sessions".into()),
                "cdamux" if word(1) == "worker" && word(2) == "ls" && !literal_safe(w) => {
                    return Some("cdamux worker ls runs only as: cdamux worker ls [--all]".into());
                }
                _ => {}
            }
        }
        None
    }

    /// Why this `gh api` argv naming `/compare/` is not the one read accepted: GET
    /// `repos/<origin's repo>/compare/<base>...<head>`, with no other word.
    fn compare_reason(&self, argv: &[&str], cwd: &str) -> Option<String> {
        const FORM: &str = "compare runs only as one literal line with no flag: \
                            gh api repos/<this repo>/compare/<base>...<head>";
        let ["gh", "api", path] = argv else { return Some(FORM.into()) };
        let is_ref = |r: &str| {
            r.starts_with(|c: char| c.is_ascii_alphanumeric())
                && !r.contains("..")
                // `+`: default worker branches are `worker/<run>+<name>/<name>`.
                && r.chars().all(|c| js::is_word(c) || "./+-".contains(c))
        };
        let parsed = path.strip_prefix("repos/").and_then(|p| p.split_once("/compare/")).filter(|(_, range)| {
            range.split_once("...").is_some_and(|(base, head)| is_ref(base) && is_ref(head))
        });
        let Some((repo, _)) = parsed else { return Some(FORM.into()) };
        let (status, url) = git_run(cwd, &["remote", "get-url", "origin"]);
        let origin = ["https://github.com/", "git@github.com:", "ssh://git@github.com/"]
            .iter()
            .find_map(|p| url.strip_prefix(p))
            .map(|r| r.trim_end_matches('/').trim_end_matches(".git"));
        (status != 0 || !self.own_repo(cwd) || !origin.is_some_and(|o| o.eq_ignore_ascii_case(repo)))
            .then(|| FORM.into())
    }

    /// Why the `rtk …` argv is refused: not in the table, rtk off, the wrapped argv refused
    /// by the rules above, or not covered by the worker allow rules.
    fn rtk_reason(&self, argv: &[String], cwd: &str) -> Option<String> {
        let inner = match rtk::unwrap(&argv[1..]) {
            Ok(inner) => inner,
            Err(why) => return Some(why),
        };
        if self.settings.is_empty() || rtk::env(&self.cdamux_home).is_none() {
            return Some("rtk is not set up for this worker (no --settings / --cdamux-home)".into());
        }
        if let Some(why) = rtk::gate_reason() {
            return Some(format!("rtk is off: {why}"));
        }
        let inner = inner?; // a local report runs nothing else
        let Some(line) = quoted(&inner) else { return Some(RTK_FORM.into()) };
        if let Some(why) = self.reason(&line, cwd) {
            return Some(why);
        }
        (!self.covered(&inner, cwd)).then(|| format!("{line} is not on the worker allowlist, with or without rtk"))
    }

    /// Whether the worker's own permission rules let `w` run: an allow rule (or a built-in
    /// reader), no deny rule, no secret dir. False when the settings cannot be read.
    fn covered(&self, w: &[String], cwd: &str) -> bool {
        let Some(doc) = std::fs::read_to_string(&self.settings).ok().and_then(|s| js::parse(&s)) else { return false };
        let rules = &doc["permissions"];
        let (Ok(allow), Ok(deny)) = (bash_rules(&rules["allow"]), bash_rules(&rules["deny"])) else { return false };
        let line = w.join(" ");
        !w.iter().any(|x| secret_word(x, cwd))
            && !deny.iter().any(|r| glob_matches(r, &line))
            && (is_reader(w) || allow.iter().any(|r| glob_matches(r, &line)))
    }

    /// For a command the guard did not refuse: the command to run instead, approved (an rtk
    /// line, or the rtk form of a covered one), `None` to leave it to the host, `Err` to
    /// block it.
    fn rtk_command(&self, cmd: &str, cwd: &str) -> Result<Option<String>, String> {
        let t = js::trim(cmd);
        let Some(env) = rtk::env(&self.cdamux_home).filter(|_| !self.settings.is_empty()) else { return Ok(None) };
        let Some(w) = literal_commands(t).filter(|c| c.len() == 1).and_then(|mut c| c.pop()) else { return Ok(None) };
        let prefix: String = env.iter().map(|(k, v)| format!("{k}={v} ")).collect();
        if w[0] == "rtk" {
            return Ok(Some(format!("{prefix}{t}"))); // judged by rtk_reason
        }
        // Never a push line, and no compressed read of a file (ADR: cat, head, tail, git show).
        let read = ["cat", "head", "tail"].contains(&w[0].as_str()) || (w[0] == "git" && w.get(1).is_some_and(|s| s == "show"));
        // Only a line whose `rtk` form the closed table maps back to itself.
        let in_table = matches!(rtk::unwrap(&w), Ok(Some(inner)) if inner == w);
        if read || !in_table || t.to_ascii_lowercase().contains("push") || !self.covered(&w, cwd) {
            return Ok(None);
        }
        if let Some(why) = rtk::gate_reason() {
            eprintln!("worker push guard: rtk is off ({why}); the command runs unchanged");
            return Ok(None);
        }
        match rtk::rewrite(t, cwd, &env) {
            rtk::Rewrite::Rtk => Ok(Some(format!("{prefix}rtk {t}"))),
            rtk::Rewrite::Unchanged => Ok(None),
            rtk::Rewrite::Block(why) => Err(why),
        }
    }

    /// Why a line that mentions a push is refused, or `None`.
    fn push_reason(&self, t: &str, cwd: &str) -> Option<String> {
        let own = self.own.as_str();
        let prefixed = ["+", "-", "refs/", "heads/", "tags/", "remotes/"].iter().any(|p| own.starts_with(p));
        if own.is_empty() || own == self.default || prefixed {
            return Some("this worker may not push (no own branch)".into());
        }
        let dst = format!("HEAD:refs/heads/{own}");
        let lease = format!("--force-with-lease[=refs/heads/{own}[:<40-hex sha>]]");
        let form = format!("git push [-u] [{lease}] origin {dst}");
        let plain = format!(
            "a push must be one plain line: {form}. A line that only mentions it runs as literal \
             reads (cat, grep, git log|show|diff|grep …) or cdamux msg, with no $, backtick, \
             redirect or heredoc; put a commit message in a file (git commit -F <file>)"
        );
        if has_meta(t) {
            return Some(plain);
        }
        let words = js::split_runs(t, |c| c == ' ');
        if words.first() != Some(&"git") || words.get(1) != Some(&"push") {
            return Some(plain);
        }
        let (mut upstream, mut leased) = (false, false);
        let mut pos = Vec::new();
        for &a in &words[2..] {
            let seen = if a == "-u" || a == "--set-upstream" {
                &mut upstream
            } else if a == "--force-with-lease" {
                &mut leased
            } else if let Some(value) = a.strip_prefix("--force-with-lease=") {
                let mut parts = value.split(':');
                let (reference, sha, more) = (parts.next().unwrap_or(""), parts.next(), parts.next());
                let bad_sha = sha.is_some_and(|s| s.len() != 40 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
                if reference != format!("refs/heads/{own}") || more.is_some() || bad_sha {
                    return Some(format!("lease {a} is not allowed: {lease}"));
                }
                &mut leased
            } else if a.starts_with('-') {
                return Some(format!("git push {a} is not allowed: {form}"));
            } else {
                pos.push(a);
                continue;
            };
            if std::mem::replace(seen, true) {
                return Some(format!("git push {a} repeated"));
            }
        }
        // Only an explicit refs/heads destination: refmaps and symrefs cannot redirect it.
        if pos != ["origin", dst.as_str()] {
            return Some(format!("push only with an explicit destination: {form}"));
        }
        self.push_state_reason(cwd)
    }

    /// Git state that can still redirect an explicit `HEAD:refs/heads/<own>` push, or that
    /// the guard does not model: any `push.*` but `push.default` simple/current/upstream and
    /// `push.autoSetupRemote` (it only changes a push that names no refspec),
    /// `remote.pushDefault`, `remote.*.push*` (refmap, pushurl), `remote.*.mirror`,
    /// `branch.*.pushRemote`, `url.*.insteadOf` / `pushInsteadOf`, `submodule.recurse`,
    /// `core.sshCommand`, `remote.*.vcs` / `receivepack`, `protocol.ext.allow`, a credential
    /// helper other than a stock one or what `gh auth setup-git` writes, and a symbolic
    /// `refs/heads/<own>`. Fails closed: outside a git worktree, or when git config cannot
    /// be read in full (status other than 0 or 1), the push is refused.
    fn push_state_reason(&self, cwd: &str) -> Option<String> {
        if git_run(cwd, &["rev-parse", "--is-inside-work-tree"]).1 != "true" {
            return Some("push from inside the worktree".into());
        }
        let (status, out) = git_run(cwd, &["config", "-z", "--get-regexp", PUSH_CONFIG]);
        if status != 0 && status != 1 {
            return Some("git config could not be read in full; push refused".into());
        }
        if let Some(bad) = out.split('\0').find(|e| !e.is_empty() && !modeled(e)) {
            let key = bad.split('\n').next().unwrap_or("");
            return Some(format!("git config {key} can redirect a push; push refused"));
        }
        let reference = format!("refs/heads/{}", self.own);
        if git_run(cwd, &["symbolic-ref", "-q", &reference]).0 != 1 {
            return Some(format!("{reference} is a symbolic ref (or unreadable); push refused"));
        }
        None
    }

    fn kit_form(&self, args: &[&str], cwd: &str) -> bool {
        let Some((&script, rest)) = args.split_first() else { return false };
        if self.kit.is_empty() {
            return false;
        }
        if script == "migrate-layout.sh" || script.ends_with("/migrate-layout.sh") {
            return self.migrate_form(script, rest, cwd);
        }
        let joined = rest.join(" ");
        KIT_FORMS.iter().any(|(path, form)| {
            *script == format!("{}/{path}", self.kit)
                && (joined == *form || (path.ends_with("doc-hygiene.sh") && joined == format!("{form} {}", self.worktree)))
        })
    }

    /// The kit's migrate-layout.sh: exact path, `~/` skill link, or a relative path that
    /// canonicalizes to that file. A `..` segment is refused before canonicalization.
    fn is_kit_migrate(&self, script: &str, cwd: &str) -> bool {
        if self.kit.is_empty() || script.split('/').any(|s| s == "..") {
            return false;
        }
        if script != "migrate-layout.sh" && !script.ends_with("/migrate-layout.sh") {
            return false;
        }
        let expanded = match script.strip_prefix("~/") {
            Some(rest) => format!("{}/{rest}", std::env::var("HOME").unwrap_or_default()),
            None => script.to_string(),
        };
        let full = if expanded.starts_with('/') { expanded } else { js::resolve(cwd, &expanded) };
        let want = format!("{}/{MIGRATE_SCRIPT}", self.kit);
        js::realpath(&full).is_some_and(|got| js::realpath(&want).as_deref() == Some(got.as_str()))
    }

    /// `.` only when cwd is the worktree root; an absolute path to that root from anywhere.
    fn own_worktree_arg(&self, arg: &str, cwd: &str) -> bool {
        if self.root.is_empty() || arg.is_empty() || arg.starts_with('-') || arg.split('/').any(|s| s == "..") {
            return false;
        }
        js::realpath(&js::resolve(cwd, arg)).as_deref() == Some(self.root.as_str())
    }

    /// `<worktree>` or `<worktree> --dry-run`, and nothing else.
    fn migrate_form(&self, script: &str, rest: &[&str], cwd: &str) -> bool {
        if !self.is_kit_migrate(script, cwd) {
            return false;
        }
        let wt = rest.first().copied().unwrap_or("");
        let listed = KIT_FORMS.iter().any(|(path, form)| {
            path.ends_with("migrate-layout.sh")
                && ((*form == "<worktree>" && rest.len() == 1)
                    || (*form == "<worktree> --dry-run" && rest.len() == 2 && rest[1] == "--dry-run"))
        });
        listed && self.own_worktree_arg(wt, cwd)
    }

    /// Why `p` is not a file inside the worktree (relative unless `abs`, symlinks resolved,
    /// no `..`).
    fn path_reason(&self, p: &str, cwd: &str, abs: bool) -> Option<String> {
        if p.is_empty() || p.starts_with('-') || (p.starts_with('/') && !abs) {
            return Some(format!("name a file of the worktree by relative path: {p}"));
        }
        if p.split('/').any(|s| s == "..") {
            return Some(format!("path {p} contains .."));
        }
        let Some(real) = js::realpath(&js::resolve(cwd, p)).filter(|r| std::path::Path::new(r).is_file()) else {
            return Some(format!("{p} is not a file"));
        };
        (!self.in_root(&real)).then(|| format!("{p} is outside the worktree"))
    }

    /// Why the words of a `nix …` line (not `nix develop`) are not a listed flake form.
    fn nix_reason(&self, w: &[&str], cwd: &str) -> Option<String> {
        if w.iter().any(|a| !is_nix_attr(a) && has_meta(a)) {
            return Some(NIX_FORM.into());
        }
        let Some(real) = js::realpath(cwd) else { return Some(NIX_FORM.into()) };
        if !self.in_root(&real) {
            return Some(format!("{NIX_FORM} (cwd outside the worktree)"));
        }
        let sub = w.get(1).copied().unwrap_or("");
        let a = w.get(2..).unwrap_or_default();
        let ok = match (sub, a) {
            ("flake", ["update", input]) => is_nix_input(input),
            ("flake", ["lock", "--update-input", input]) => is_nix_input(input),
            ("flake", ["check"]) => true,
            // Both flags always: no lock file update, no build during evaluation.
            ("flake", ["metadata" | "show", rest @ ..]) => {
                let rest = match rest.split_first() {
                    Some((r, more)) if self.listed_flake(r) => more,
                    _ => rest,
                };
                matches!(
                    rest,
                    ["--no-update-lock-file", "--no-allow-import-from-derivation"]
                        | ["--no-update-lock-file", "--no-allow-import-from-derivation", "--json"]
                )
            }
            ("build", [attr, flags @ ..]) => {
                is_nix_attr(attr)
                    && flags
                        .iter()
                        .enumerate()
                        .all(|(i, f)| ["--no-link", "-L", "--dry-run"].contains(f) && !flags[..i].contains(f))
            }
            // A free --apply expression can fetch (and carry data out) or build.
            ("eval", [attr, flags @ ..]) => {
                let (mut format, mut apply) = (0, 0);
                let mut words = flags.iter();
                while let Some(&flag) = words.next() {
                    match flag {
                        "--raw" | "--json" => format += 1,
                        "--apply" if matches!(words.next(), Some(&("builtins.length" | "builtins.attrNames"))) => {
                            apply += 1
                        }
                        _ => return Some(NIX_FORM.into()),
                    }
                }
                is_nix_attr(attr) && format <= 1 && apply <= 1
            }
            _ => false,
        };
        (!ok).then(|| NIX_FORM.into())
    }

    /// A listed ref, or that ref pinned to a full revision.
    fn listed_flake(&self, r: &str) -> bool {
        self.flake_refs.iter().any(|listed| {
            r.strip_prefix(listed.as_str()).is_some_and(|rest| {
                rest.is_empty()
                    || rest.strip_prefix('/').is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            })
        })
    }

    fn mise_reason(&self, args: &[&str], cwd: &str) -> Option<String> {
        let sub = args.first().copied().unwrap_or("");
        let a = args.get(1..).unwrap_or_default();
        let form = || Some(MISE_FORM.to_string());
        if !a.iter().all(|x| is_mise_word(x)) {
            return form();
        }
        match sub {
            "ls-remote" if (1..=2).contains(&a.len()) => None,
            "registry" if a.len() <= 1 => None,
            "install" => match js::realpath(cwd) {
                Some(real) if self.in_root(&real) => None,
                Some(_) => Some(format!("{MISE_FORM} (cwd outside the worktree)")),
                None => form(),
            },
            _ => form(),
        }
    }

    /// Why the words of one plain line are not a repo tool run, or `None`. `mise exec --`
    /// and `nix develop [.#<attr>] -c|--command` may wrap one tool (not each other): they
    /// run anything else.
    fn tool_reason(&self, w: &[&str], cwd: &str, wrapped: bool) -> Option<String> {
        let cmd = w.first().copied().unwrap_or("");
        let args = w.get(1..).unwrap_or_default();
        let arg = |i: usize| args.get(i).copied().unwrap_or("");
        // As the refusal reads when there is no argument at all.
        let file = |i: usize| match args.get(i) {
            Some(p) => self.path_reason(p, cwd, false),
            None => Some("name a file of the worktree by relative path: undefined".into()),
        };
        if !wrapped && cmd == "mise" {
            if arg(0) == "exec" && arg(1) == "--" {
                return self.tool_reason(&args[2..], cwd, true);
            }
            return self.mise_reason(args, cwd);
        }
        // Index of -c after an optional .#<attr>.
        let c = if is_nix_attr(arg(1)) { 2 } else { 1 };
        if !wrapped && cmd == "nix" && arg(0) == "develop" && ["-c", "--command"].contains(&arg(c)) {
            return self.tool_reason(&args[c + 1..], cwd, true);
        }
        match cmd {
            "cargo" => args.contains(&"install").then(|| "cargo install is not allowed".into()),
            "make" | "just" => None,
            "node" => file(0),
            "bash" | "sh" if arg(0) == "-n" => {
                // -n parses without running anything: a syntax check of one worktree file.
                if args.len() == 2 {
                    file(1)
                } else {
                    Some(format!("{cmd} -n <file of the worktree>"))
                }
            }
            "bash" | "sh" if self.is_kit_migrate(arg(0), cwd) => {
                if self.kit_form(args, cwd) { None } else { Some(MIGRATE_FORM.into()) }
            }
            "bash" | "sh" if self.kit_form(args, cwd) => None,
            "bash" | "sh" | "source" | "." => file(0),
            _ => {
                if let Some(subs) = npm_subs(cmd) {
                    let global = args.iter().any(|a| {
                        *a == "-g" || ["--global", "--prefix", "--location"].iter().any(|f| a.starts_with(f))
                    });
                    return (!subs.contains(&arg(0)) || global).then(|| format!("{cmd} {} is not allowed", arg(0)));
                }
                if cmd.starts_with("./") || cmd.starts_with("scripts/") {
                    return self.path_reason(cmd, cwd, false);
                }
                Some(TOOL_FORM.into())
            }
        }
    }

    /// Why `gh release|run download` may write outside the worktree, or `None`: only from a
    /// literal fast-path line (no `cd` before it) run in the worktree, into a
    /// -D/--dir/-O/--output target whose deepest existing directory resolves (symlinks
    /// included) inside the worktree.
    fn download_reason(&self, rest: &[&str], cwd: &str, precise: bool) -> Option<String> {
        let real = js::realpath(cwd).unwrap_or_default();
        if !precise || !self.in_root(&real) {
            return Some("gh … download runs only as a plain read line from the worktree".into());
        }
        let inside = |p: &str| {
            let mut d = js::resolve(&real, p);
            loop {
                if let Some(r) = js::realpath(&d) {
                    return self.in_root(&r);
                }
                if d == "/" {
                    return false;
                }
                d = js::dirname(&d).to_string();
            }
        };
        let outside = rest.iter().enumerate().any(|(i, x)| {
            let after_flag = i > 0 && ["-D", "-O", "--dir", "--output"].contains(&rest[i - 1]);
            let target = if after_flag {
                Some(*x)
            } else {
                x.strip_prefix("--dir=").or_else(|| x.strip_prefix("--output=")).or_else(|| {
                    let glued = x.strip_prefix("-D").or_else(|| x.strip_prefix("-O")).filter(|v| !v.is_empty())?;
                    Some(glued.strip_prefix('=').unwrap_or(glued))
                })
            };
            target.is_some_and(|t| !inside(t))
        });
        outside.then(|| "gh … download writes only inside the worktree".into())
    }

    /// gh resolves its repo from the git repo around cwd: a bare repo or a `.git` file the
    /// worker writes inside the worktree would aim gh writes elsewhere. True only when,
    /// from cwd, both the top level and the git dir are the worktree's own (realpaths;
    /// false when git fails).
    fn own_repo(&self, cwd: &str) -> bool {
        let real = |dir: &str, flag: &str| match git_run(dir, &["rev-parse", flag]) {
            (0, out) if !out.is_empty() => js::realpath(&out).unwrap_or_default(),
            _ => String::new(),
        };
        if self.root.is_empty() || real(cwd, "--show-toplevel") != self.root {
            return false;
        }
        let git_dir = real(cwd, "--absolute-git-dir");
        !git_dir.is_empty() && git_dir == real(&self.root, "--absolute-git-dir")
    }

    /// Why the `gh …` argv is refused, or `None`. `precise`: the line is literal fast-path
    /// commands only, so the argv is exactly what runs.
    fn gh_reason(&self, argv: &[&str], cwd: &str, precise: bool) -> Option<String> {
        let args = &argv[1..];
        let mut a = args;
        while let Some(first) = a.first().filter(|f| f.starts_with("-R") || f.starts_with("--repo")) {
            let skip = if ["-R", "--repo"].contains(first) { 2 } else { 1 };
            a = a.get(skip..).unwrap_or_default();
        }
        let group = a.first().copied().unwrap_or("");
        let sub = a.get(1).copied().unwrap_or("");
        let rest = a.get(2..).unwrap_or_default();
        if GH_FREE.contains(&group) {
            return None;
        }
        if group == "api" {
            if argv.iter().any(|x| x.contains("/compare/")) {
                return match precise {
                    true => self.compare_reason(argv, cwd),
                    false => Some("gh api …/compare/… runs only as one literal line".into()),
                };
            }
            let all: Vec<&str> = std::iter::once(sub).chain(rest.iter().copied()).collect();
            return gh_api_write(&all)
                .then(|| "gh api is read-only: GET, no fields, --input, --hostname or method override".into());
        }
        let command = format!("{group} {sub}");
        if !GH_ALLOW.contains(&command.as_str()) {
            return Some(format!(
                "gh {command} is not allowed: gh {} | {} | api (GET)",
                GH_ALLOW.join(" | "),
                GH_FREE.join(" | ")
            ));
        }
        if command == "issue create" && !self.issue_create {
            return Some("gh issue create is only for a planner worker (cdamux worker spawn --planner)".into());
        }
        if sub == "download" {
            return self.download_reason(rest, cwd, precise);
        }
        if let Some(spec) = gh_write_flags(&command) {
            if !precise {
                return Some(format!("gh {command} runs only as a literal line (no $, redirect or cd)"));
            }
            if !self.own_repo(cwd) {
                return Some(format!("gh {command} runs only from inside the worktree's own repo"));
            }
            // `-[^-]*R`: -R also inside a short cluster.
            if a.len() < args.len() || rest.iter().any(|x| js::short_cluster_has(x, "R") || x.starts_with("--repo")) {
                return Some(format!("gh {command} only on the worktree's own repo (no -R/--repo)"));
            }
            let table = flag_table(spec);
            let write = match gh_write_args(rest, &table) {
                Ok(w) => w,
                Err(bad) => {
                    let known: Vec<&str> = table.iter().map(|(f, _)| f.as_str()).collect();
                    return Some(format!("gh {command} {bad} is not allowed: {}", known.join(" ")));
                }
            };
            let takes_number = ["pr comment", "pr checkout", "issue comment"].contains(&command.as_str());
            if !write.targets.is_empty() && !(takes_number && write.targets.len() == 1 && is_number(write.targets[0])) {
                // pr edit stays on the worker's own PR: point at the form that works.
                if sub == "edit" {
                    return Some("gh pr edit only edits this branch's PR: run gh pr edit --body-file <file> with no number".into());
                }
                return Some(format!("gh {command} targets only a number of the current repo (no URL, owner/repo or branch)"));
            }
            // The OS resolves `..`.
            let exists = |p: &&&str| {
                let full = if p.starts_with('/') { p.to_string() } else { format!("{cwd}/{p}") };
                std::fs::metadata(full).is_ok()
            };
            let bodies = write.bodies.iter().filter(|p| !self.scratch_file(p, cwd));
            let posted = write.files.iter().chain(bodies).chain(write.attach.iter().filter(exists));
            for p in posted {
                if let Some(why) = self.path_reason(p, cwd, true) {
                    return Some(format!("gh {command} posts only files of the worktree: {why}"));
                }
            }
        }
        if group == "auth" && rest.iter().any(|x| is_flag(x, "--show-token") || js::short_cluster_has(x, "t")) {
            return Some("gh auth status --show-token is not allowed".into());
        }
        None
    }
}

fn message(why: &str) -> String {
    format!(
        "worker push guard: {why} (ADR-019). A denied command is an escalation \
         to the maintainer through the orchestrator; never work around it."
    )
}

/// The guard's message when `args` refuse `cmd` run from `cwd`.
pub fn verdict(args: &[String], cmd: &str, cwd: &str) -> Option<String> {
    Guard::new(args).reason(cmd, cwd).map(|why| message(&why))
}

/// The hook answer that runs `command` in place of the typed one, approved.
fn approval(tool_input: &serde_json::Value, command: String) -> serde_json::Value {
    let mut updated = tool_input.clone();
    updated["command"] = command.into();
    serde_json::json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "allow",
        "permissionDecisionReason": "cda-hook: allowed by the worker rules, run through rtk",
        "updatedInput": updated,
    }})
}

/// The hook: payload on stdin, exit 2 and the reason on stderr to block the call.
pub fn run(args: &[String]) -> u8 {
    let raw = js::read_stdin();
    if js::trim(&raw).is_empty() {
        return 0; // no hook payload: nothing to judge
    }
    let refused = match js::parse(&raw) {
        // A payload that cannot be read cannot be judged: refused.
        None => Some(message("unreadable hook payload")),
        Some(input) => {
            let tool = input["tool_name"].as_str().unwrap_or("");
            let cmd = match tool {
                "Bash" => js::string(&input["tool_input"]["command"]),
                _ => String::new(),
            };
            // The template hooks Edit / Write too, for this check only (K3).
            if let Some(why) = fluffmind::tool_reason(tool, &input["tool_input"], &js::cwd_of(&input)) {
                Some(fluffmind::message(&why))
            } else if cmd.is_empty() {
                None
            } else {
                let cwd = js::cwd_of(&input);
                verdict(args, &cmd, &cwd).or_else(|| match Guard::new(args).rtk_command(&cmd, &cwd) {
                    Ok(command) => {
                        if let Some(command) = command {
                            println!("{}", approval(&input["tool_input"], command));
                        }
                        None
                    }
                    Err(why) => Some(message(&why)),
                })
            }
        }
    };
    match refused {
        None => 0,
        Some(msg) => {
            eprintln!("{msg}");
            2
        }
    }
}

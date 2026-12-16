//! Codex worker guard (ADR-019 amendment 2026-12-08): the PreToolUse hook of a cdamux Codex
//! worker, rendered into its own CODEX_HOME as
//! `cda-hook codex-guard <own> <default> <worktree> <kit> <settings.json> <cdamux>`
//! with `onFailure: "block"`. Codex runs it before every hooked tool call, also before the
//! exec policy, so it judges the commands `prefix_rule` allows outside the sandbox too.
//! git and gh never leave the sandbox (worker-codex.rules): network git is `<cdamux> worker
//! push|fetch|pr-create`, which cdamux runs hardened (worker_git.rs); only those and
//! `<cdamux> msg` run outside the sandbox, `<cdamux>` being cdamux's absolute path (a bare
//! `cdamux` would resolve through PATH: refused).
//! - Every command runs from inside the worktree (the tool's working dir, symlinks resolved).
//! - Bash: a literal line only (no `$`, redirect, heredoc: [`literal_commands`]); `git push`
//!   and `gh` are refused with the helper to use; each other simple command goes through the
//!   push guard (same rules as the Claude hook), then the Claude worker allowlist of
//!   <settings.json> (`Bash(…)` allow / deny rules); Claude's built-in readers count as
//!   allowed. A word naming a secret dir (~/.ssh, ~/.gnupg, ~/.aws, ~/.config/gh, ~/.codex,
//!   $CODEX_HOME) or any `.codex` dir is refused, and so are git options that run a program
//!   ([`git_reason`]; sandboxed anyway, refused as a second layer).
//! - apply_patch (Edit / Write): every file the patch adds, updates, deletes or moves to
//!   resolves inside <worktree>.
//! - Anything else (MCP tools, unknown tools): refused.
//!
//! Exit 2 with the reason on stderr blocks the call (Codex hooks docs); a crash blocks too
//! through `onFailure: "block"` and the `|| exit 2` of the rendered command.

use crate::js;
use crate::push_guard::{literal_commands, literal_safe, Guard};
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
/// any `.codex` dir: git runs outside the sandbox, and `git mv x .codex/rules/…` would
/// plant project rules that load if someone marks the repo trusted.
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

/// A rule glob: literal text, `*` (see [`Wild`]).
#[derive(Clone, Copy, PartialEq)]
pub enum Wild {
    /// `.*`: anything but a line end.
    Line,
    /// `[^/]*`: one path name.
    Name,
}

pub enum Part {
    Char(char),
    Any(Wild),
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
            Part::Any(wild) => {
                for i in 1..=text.len() {
                    let c = text[i - 1];
                    let ok = match wild {
                        Wild::Line => !js::is_line_end(c),
                        Wild::Name => c != '/',
                    };
                    reach[i] = reach[i] || (reach[i - 1] && ok);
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
        .map(|g| g.chars().map(|c| if c == '*' { Part::Any(Wild::Line) } else { Part::Char(c) }).collect())
        .collect())
}

/// git runs outside the sandbox (exec-policy `allow`): refuse the options that make it run
/// another program (`--upload-pack`, `--receive-pack`, `--exec`, any unique abbreviation;
/// `rebase -x|-i|--interactive`) or fetch from anything but origin (another local repo
/// would be pushed out on the own branch).
fn git_reason(w: &[String]) -> Option<String> {
    if w.first()? != "git" {
        return None;
    }
    let sub = w.get(1).map(String::as_str).unwrap_or("");
    let a = w.get(2..).unwrap_or_default();
    for x in a.iter().take_while(|x| *x != "--") {
        let long = x.strip_prefix("--").map(|r| r.split('=').next().unwrap_or("")).filter(|l| !l.is_empty());
        if let Some(l) = long.filter(|l| ["upload-pack", "receive-pack", "exec"].iter().any(|o| o.starts_with(l))) {
            return Some(format!("git {sub} --{l} runs a program"));
        }
        if sub == "rebase" && (long.is_some_and(|l| "interactive".starts_with(l)) || js::short_cluster_has(x, "xi")) {
            return Some("git rebase -x / -i run a program or an editor".into());
        }
    }
    let from = a.iter().find(|x| !x.starts_with('-'));
    (sub == "fetch" && from.is_some_and(|f| f != "origin")).then(|| "git fetch only from origin".into())
}

/// cdamux's network helpers, run by cdamux outside the sandbox on the worker's own branch;
/// cdamux checks their arguments itself. (argv already normalized: the absolute cdamux path
/// reads `cdamux`).
fn is_helper(w: &[String]) -> bool {
    matches!(w, [c, worker, sub, ..] if c == "cdamux" && worker == "worker" && ["push", "fetch", "pr-create"].contains(&sub.as_str()))
}

/// Network git / gh a Codex worker types, and the helper to use instead.
fn network_reason(w: &[String], cdamux: &str) -> Option<String> {
    let cmd = w.first().map(String::as_str).unwrap_or("");
    let sub = w.get(1).map(String::as_str).unwrap_or("");
    if cmd == "git" && sub == "push" {
        return Some(format!("git push does not run in a Codex worker: use {cdamux} worker push [--force-with-lease]"));
    }
    if cmd == "git" && (sub == "fetch" || sub == "pull") {
        return Some(format!("git {sub} does not run in a Codex worker: use {cdamux} worker fetch"));
    }
    (cmd == "gh" || cmd.ends_with("/gh")).then(|| {
        format!("gh does not run in a Codex worker: use {cdamux} worker pr-create --title <t> --body-file <file>")
    })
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

struct Codex {
    guard: Guard,
    settings: String,
    /// cdamux's absolute path; empty when not given.
    cdamux: String,
}

impl Codex {
    fn permissions(&self) -> Option<Value> {
        let doc = js::parse(&std::fs::read_to_string(&self.settings).ok()?)?;
        (!doc.is_null()).then(|| doc["permissions"].clone())
    }

    fn bash_reason(&self, cmd: &str, cwd: &str) -> Option<String> {
        if !self.guard.in_root(&realish(cwd)) {
            return Some(format!("commands run only from inside the worktree, not {cwd}"));
        }
        let Some(typed) = literal_commands(js::trim(cmd)) else {
            return Some("a Codex worker runs plain literal lines only: no $, backticks, redirects or heredocs".into());
        };
        let cdamux = self.cdamux.as_str();
        let name = if cdamux.is_empty() { "cdamux" } else { cdamux };
        // cdamux only by its absolute path (the one the rules let out of the sandbox).
        let bare = typed.iter().find(|w| w[0] != cdamux && (w[0] == "cdamux" || w[0].ends_with("/cdamux")));
        if let Some(w) = bare {
            let what = w.iter().skip(1).take(2).cloned().collect::<Vec<_>>().join(" ");
            return Some(format!("type cdamux by its absolute path: {name} {what} …"));
        }
        let mut cmds = typed;
        let mut cmd = cmd.to_string();
        if !cdamux.is_empty() {
            for w in cmds.iter_mut().filter(|w| w[0] == cdamux) {
                w[0] = "cdamux".into();
            }
            cmd = cmd.replace(cdamux, "cdamux");
        }
        let unreadable = || Some("worker allowlist unreadable".to_string());
        let Some(rules) = self.permissions() else { return unreadable() };
        let (Ok(allow), Ok(deny)) = (bash_rules(&rules["allow"]), bash_rules(&rules["deny"])) else {
            return unreadable();
        };
        if let Some(net) = cmds.iter().find_map(|w| network_reason(w, name)) {
            return Some(net);
        }
        // The push guard judges the line as typed; with a helper (whose name says "push")
        // each other command's plain argv instead (quoting dropped: it only refuses more).
        let any_helper = cmds.iter().any(|w| is_helper(w));
        if !any_helper {
            if let Some(whole) = self.guard.reason(&cmd, cwd) {
                return Some(whole);
            }
        }
        for w in cmds.iter().filter(|w| !is_helper(w)) {
            let line = w.join(" ");
            if any_helper {
                if let Some(why) = self.guard.reason(&line, cwd) {
                    return Some(why);
                }
            }
            if w.iter().any(|x| secret_word(x, cwd)) {
                return Some(format!("{line}: secret dirs and .codex are off limits"));
            }
            if deny.iter().any(|r| glob_matches(r, &line)) {
                return Some(format!("{line} is denied for workers"));
            }
            if let Some(why) = git_reason(w) {
                return Some(why);
            }
            if !literal_safe(w) && !allow.iter().any(|r| glob_matches(r, &line)) {
                return Some(format!("{} is not on the worker allowlist", w[0]));
            }
        }
        None
    }

    /// `Edit(/<abs glob>)` rules of the settings other than the worktree one (the orch.sh
    /// reviewer's verdict file): `**` any path, `*` one name.
    fn edit_rules(&self) -> Vec<Vec<Part>> {
        let Some(rules) = self.permissions() else { return Vec::new() };
        rules["allow"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| rule_body(r, "Edit(/").filter(|g| g.starts_with('/')))
            .map(|g| {
                let mut parts = Vec::new();
                let mut chars = g.chars().peekable();
                while let Some(c) = chars.next() {
                    parts.push(match c {
                        '*' if chars.next_if_eq(&'*').is_some() => Part::Any(Wild::Line),
                        '*' => Part::Any(Wild::Name),
                        c => Part::Char(c),
                    });
                }
                parts
            })
            .collect()
    }

    /// Why writing `files` (an apply_patch envelope's, or an Edit / Write `file_path`) may not
    /// run: there must be some, all in the worktree.
    fn patch_reason(&self, files: Vec<&str>, cwd: &str) -> Option<String> {
        if files.is_empty() {
            return Some("apply_patch with no file header".into());
        }
        let extra = self.edit_rules();
        let bad = files.iter().find(|f| {
            let real = realish(&js::resolve(cwd, f));
            if f.split('/').any(|s| s == ".." || s == ".codex") {
                return true;
            }
            // Real path: a link cannot widen it.
            !self.guard.in_root(&real) && !extra.iter().any(|r| glob_matches(r, &real))
        });
        bad.map(|f| format!("apply_patch writes only inside the worktree: {f}"))
    }

    /// Why the tool call of this payload is refused, or `None`.
    fn reason(&self, input: &Value, worktree: &str) -> Option<String> {
        // Codex sends snake_case (`tool_name: "Bash"`), Grok Build camelCase (`toolName:
        // "run_terminal_command"`, its name for Claude's Bash).
        let raw_tool = js::string(js::or(&input["tool_name"], &input["toolName"]));
        let tool = if raw_tool == "run_terminal_command" { "Bash" } else { &raw_tool };
        let tool_input = js::or(&input["tool_input"], &input["toolInput"]);
        // The tool's own working dir when the payload names one, resolved like Codex does
        // (against the turn cwd); every check below runs from it.
        let workdir = js::or(&tool_input["workdir"], &tool_input["cwd"]).as_str().unwrap_or(".");
        let cwd = js::resolve(&js::cwd_of(input), workdir);
        let command = &tool_input["command"];
        if worktree.is_empty() {
            return Some("no worktree".into());
        }
        if let Some(why) = crate::fluffmind::tool_reason(tool, tool_input, &cwd) {
            return Some(why);
        }
        match tool {
            "Bash" => match command.as_str().filter(|c| !js::trim(c).is_empty()) {
                Some(c) => self.bash_reason(c, &cwd),
                None => Some("no command in the hook payload".into()),
            },
            "apply_patch" | "Edit" | "Write" => {
                let patch = js::string(command);
                let files = match tool_input["file_path"].as_str() {
                    Some(f) => vec![f],
                    None => patch_files(&patch),
                };
                self.patch_reason(files, &cwd)
            }
            "" => Some("this tool is not available to workers".into()),
            other => Some(format!("{other} is not available to workers")),
        }
    }
}

/// The hook: payload on stdin, exit 2 and the reason on stderr to block the call.
pub fn run(args: &[String]) -> u8 {
    let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
    let codex = Codex { guard: Guard::new(args), settings: arg(4), cdamux: arg(5) };
    let why = match js::parse(&js::read_stdin()) {
        Some(input) => codex.reason(&input, &arg(2)),
        None => Some("no hook payload".into()),
    };
    match why {
        None => 0,
        Some(why) => {
            eprintln!(
                "worker codex guard: {why} (ADR-019). A denied command is an escalation \
                 to the maintainer through the orchestrator; never work around it."
            );
            2
        }
    }
}

//! `rtk <cmd …>` (ADR-019 amendment 2026-12-12): the closed table that maps an rtk line to
//! the argv it runs, so the guard judges that argv. rtk runs any subcommand it does not know
//! as a raw command: anything outside the table is refused.
//!
//! Also the worker side of running rtk: the env every rtk command gets, the gate (no user
//! pipeline file) and the `rtk rewrite` query.

use std::process::{Command, Stdio};

/// Subcommands that run the tool of the same name with its arguments.
const TOOLS: [&str; 34] = [
    "git", "gh", "cargo", "go", "pytest", "mypy", "ruff", "jest", "vitest", "playwright", "tsc", "prettier", "next",
    "golangci-lint", "pnpm", "npm", "npx", "pip", "prisma", "docker", "kubectl", "aws", "psql", "gt", "curl", "wget",
    "ls", "tree", "wc", "grep", "rg", "find", "ast-grep", "diff",
];
/// Subcommands that run whatever command follows them.
const WRAPPERS: [&str; 5] = ["bypass", "proxy", "test", "err", "summary"];
/// File readers, judged as `cat <file>`.
const READERS: [&str; 5] = ["read", "smart", "json", "log", "deps"];
/// `rtk read` flags, and whether each takes a value.
const READ_FLAGS: [(&str, bool); 5] = [
    ("--level", true),
    ("--max-lines", true),
    ("--head-lines", true),
    ("--tail-lines", true),
    ("--line-numbers", false),
];
const GLOBAL_FLAGS: [&str; 5] = ["-v", "-vv", "-vvv", "--verbose", "--skip-env"];

/// The argv that `rtk <args>` runs; `None` for a local report, which runs no other command.
pub fn unwrap(args: &[String]) -> Result<Option<Vec<String>>, String> {
    let skip = args.iter().take_while(|a| GLOBAL_FLAGS.contains(&a.as_str())).count();
    let Some((sub, rest)) = args[skip..].split_first() else { return Err("rtk with no subcommand".into()) };
    let sub = sub.as_str();
    let no = |why: &str| Err(format!("rtk {sub}: {why}"));
    if READERS.contains(&sub) {
        return reader(sub, rest).map(Some);
    }
    if TOOLS.contains(&sub) {
        return Ok(Some(std::iter::once(sub.to_string()).chain(rest.iter().cloned()).collect()));
    }
    if WRAPPERS.contains(&sub) {
        // Anywhere: rtk may read it as its own flag after the command too.
        if rest.iter().any(|a| a.split('=').next() == Some("--shell")) {
            return no("--shell runs a whole script");
        }
        return match rest.first() {
            Some(c) if c.starts_with('-') => no("no flag before the wrapped command"),
            Some(c) if c == "rtk" || c.ends_with("/rtk") => no("one rtk prefix at most"),
            Some(_) => Ok(Some(rest.to_vec())),
            None => no("no command to run"),
        };
    }
    match sub {
        // --reset / --yes delete the tracking data.
        "gain" if rest.iter().any(|a| a.starts_with("--reset") || a.starts_with("--yes") || a == "-y") => {
            no("--reset / --yes delete the tracking data")
        }
        "gain" | "discover" | "session" => Ok(None),
        _ => no("rtk subcommand not allowed for workers"),
    }
}

fn reader(sub: &str, rest: &[String]) -> Result<Vec<String>, String> {
    let mut files = vec!["cat".to_string()];
    let mut i = 0;
    while let Some(a) = rest.get(i) {
        i += 1;
        if !a.starts_with('-') {
            files.push(a.clone());
            continue;
        }
        let name = a.split('=').next().unwrap_or("");
        match READ_FLAGS.iter().find(|(f, _)| sub == "read" && *f == name) {
            Some((_, value)) => i += usize::from(*value && !a.contains('=')),
            None => return Err(format!("rtk {sub} {a} is not allowed")),
        }
    }
    if files.len() == 1 {
        if sub != "deps" {
            return Err(format!("rtk {sub}: name the file"));
        }
        files.push(".".into());
    }
    Ok(files)
}

/// The assignments put before every rtk command of a worker (verified v1.3.0 variables):
/// telemetry and recall off, no TOML filters, tracking under the cdamux home. There is no
/// config redirect, and `XDG_CONFIG_HOME` would also move the wrapped git / gh config.
/// `None` when the cdamux home is unknown or cannot be written as a bare word.
pub fn env(cdamux_home: &str) -> Option<[(&'static str, String); 4]> {
    let bare = |c: char| c.is_ascii_alphanumeric() || "_./@+,-".contains(c);
    (cdamux_home.starts_with('/') && cdamux_home.chars().all(bare)).then(|| {
        [
            ("RTK_TELEMETRY_DISABLED", "1".into()),
            ("RTK_RECALL", "0".into()),
            ("RTK_NO_TOML", "1".into()),
            ("RTK_DB_PATH", format!("{cdamux_home}/rtk/history.db")),
        ]
    })
}

/// Why rtk may not run at all: a user pipeline file (workers get the built-in `rtk:default`
/// only), or project files forced to load. Project files are otherwise skipped until
/// `rtk trust`, which the table refuses.
pub fn gate_reason() -> Option<String> {
    if std::env::var_os("RTK_TRUST_PROJECT_FILTERS").is_some() {
        return Some("RTK_TRUST_PROJECT_FILTERS is set".into());
    }
    let var = |name: &str| std::env::var(name).ok().filter(|v| v.starts_with('/'));
    let Some(config) = var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| format!("{h}/.config"))) else {
        return Some("no config dir".into());
    };
    ["rtk/pipeline.toml", "rtk/pipelines"]
        .iter()
        .map(|f| format!("{config}/{f}"))
        .find(|f| std::fs::symlink_metadata(f).is_ok())
        .map(|f| format!("user pipeline file {f}"))
}

/// What `rtk rewrite` says about a line the guard allowed.
pub enum Rewrite {
    /// Run `rtk <line>`.
    Rtk,
    /// Run the line as typed.
    Unchanged,
    /// A pipeline rule denied it, with its message.
    Block(String),
}

/// Ask `rtk rewrite` about `line`. Exit 0 and 3 print a rewrite (3 only leaves the approval
/// to the host), 1 has none, 2 is a deny: blocking when a message comes with it. Only the
/// exact `rtk <line>` form is taken (`cat` → `rtk read` and the like are not), so nothing
/// runs that the guard did not judge. rtk missing or failing leaves the line unchanged.
pub fn rewrite(line: &str, cwd: &str, env: &[(&str, String)]) -> Rewrite {
    let out = Command::new("rtk")
        .args(["rewrite", line])
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output();
    let Ok(out) = out else { return Rewrite::Unchanged };
    let said = String::from_utf8_lossy(&out.stdout);
    let said = said.trim();
    match out.status.code() {
        Some(0 | 3) if said.strip_prefix("rtk ") == Some(line) => Rewrite::Rtk,
        Some(2) if !said.is_empty() => Rewrite::Block(said.to_string()),
        _ => Rewrite::Unchanged,
    }
}

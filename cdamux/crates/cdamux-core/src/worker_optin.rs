//! Per-project opt-in command prefixes for Claude workers (ADR-019 amendment 2026-12-10):
//! `[worker.projects."<main checkout path>"] allow = ["pnpm exec dotenvx"]` in the user
//! config only. A file in the repo would let a worker widen its own allowlist.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::WorkerConfig;

/// Never a tool, wherever it appears first: shells, git / gh (they have their own rules) and
/// programs that run another command.
const REFUSED: [&str; 28] = [
    "bash", "sh", "zsh", "dash", "ksh", "fish", "git", "gh", "sudo", "doas", "env", "eval", "exec",
    "xargs", "nohup", "time", "timeout", "nice", "setsid", "command", "builtin", "watch", "script",
    "parallel", "stdbuf", "ionice", "chrt", "taskset",
];

/// Runners and interpreters: allowed only in front of a named tool or script.
const RUNNERS: [&str; 15] = [
    "npm", "pnpm", "yarn", "bun", "npx", "pnpx", "bunx", "mise", "nix", "uv", "uvx", "node",
    "perl", "ruby", "php",
];

/// Why `entry` may not be opted in, or `Ok` with its words joined by single spaces.
pub fn validate_entry(entry: &str) -> Result<String, String> {
    let words: Vec<&str> = entry.split_whitespace().collect();
    let bad = |why: &str| Err(format!("[worker.projects] allow entry {entry:?} {why}"));
    let plain = |w: &&str| w.chars().all(|c| c.is_ascii_alphanumeric() || "_./@+:=-".contains(c));
    let Some(first) = words.first() else {
        return bad("is empty");
    };
    if !words.iter().all(plain) {
        return bad("holds a shell metacharacter or `*`");
    }
    if first.contains('=') {
        return bad("starts with a variable assignment");
    }
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_string();
    let runner = |w: &str| RUNNERS.contains(&base(w).as_str()) || base(w).starts_with("python");
    let filler = |w: &str| w.starts_with('-') || ["exec", "dlx", "x", "run", "develop", "shell"].contains(&w);
    let Some(tool) = words.iter().find(|w| !runner(w) && !filler(w)) else {
        return bad("is a bare runner or interpreter: name the tool it runs");
    };
    if [first, tool].iter().any(|w| REFUSED.contains(&base(w).as_str())) {
        return bad("opens a shell, git, gh or a command wrapper");
    }
    // `pnpm --filter web exec` names a word, but still runs anything after `exec`.
    if runner(first) && words.last().is_some_and(|w| filler(w)) {
        return bad("ends before the tool it runs");
    }
    Ok(words.join(" "))
}

/// The main checkout of the repo `path` is in (a linked worktree's too), canonical.
fn main_checkout(path: &Path) -> Option<PathBuf> {
    let common = crate::worktree::git_stdout(path, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    Path::new(&common).parent()?.canonicalize().ok()
}

/// Validated prefixes of the project `path` belongs to; none when the config does not name
/// it. An invalid entry of that project is an error (the spawn is refused).
pub fn project_allow(cfg: &WorkerConfig, path: &Path) -> Result<Vec<String>, String> {
    if cfg.projects.is_empty() {
        return Ok(Vec::new());
    }
    let Some(root) = main_checkout(path) else {
        return Ok(Vec::new());
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    cfg.projects
        .iter()
        .filter(|(key, _)| {
            crate::account::expand_tilde(key, home.clone())
                .canonicalize()
                .is_ok_and(|k| k == root)
        })
        .flat_map(|(_, p)| p.allow.iter().map(|e| validate_entry(e)))
        .collect()
}

/// What `cdamux config check` reports.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ConfigCheck {
    /// `[[projects.roots]]` path holding `project`'s main checkout.
    pub root: Option<PathBuf>,
    /// Entries that pass [`validate_entry`], normalized.
    pub ok: Vec<String>,
    /// Refusal text of the others.
    pub refused: Vec<String>,
}

/// Validate `extra` entries, plus the config's own: those of `project` when given, all of
/// them when neither is given.
pub fn check_config(cfg: &crate::Config, project: Option<&Path>, extra: &[String]) -> ConfigCheck {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let canonical = |p: &str| crate::account::expand_tilde(p, home.clone()).canonicalize().ok();
    let main = project.and_then(|p| main_checkout(p).or_else(|| p.canonicalize().ok()));
    let configured = cfg
        .worker
        .projects
        .iter()
        .filter(|(key, _)| match project {
            Some(_) => main.is_some() && canonical(key) == main,
            None => extra.is_empty(),
        })
        .flat_map(|(_, p)| p.allow.iter());
    let mut out = ConfigCheck {
        // Roots are not `~` expanded, like project discovery.
        root: main.as_ref().and_then(|m| {
            cfg.projects
                .roots
                .iter()
                .find(|r| r.path.canonicalize().is_ok_and(|p| m.starts_with(p)))
                .map(|r| r.path.clone())
        }),
        ..Default::default()
    };
    for entry in configured.chain(extra) {
        match validate_entry(entry) {
            Ok(e) => out.ok.push(e),
            Err(why) => out.refused.push(why),
        }
    }
    out
}

/// Rendered Claude worker settings with the opted-in `prefixes` (two allow rules each, and
/// passed to the guard) and, when `unguarded`, without the guard hook. Unchanged otherwise.
pub(crate) fn customize_settings(settings: String, prefixes: &[String], unguarded: bool) -> Option<String> {
    if prefixes.is_empty() && !unguarded {
        return Some(settings);
    }
    let mut v: Value = serde_json::from_str(&settings).ok()?;
    let allow = v["permissions"]["allow"].as_array_mut()?;
    allow.extend(prefixes.iter().flat_map(|p| [json!(format!("Bash({p})")), json!(format!("Bash({p} *)"))]));
    if unguarded {
        // `rm *` is safe only with the guard narrowing it to untracked worktree files.
        allow.retain(|r| r != "Bash(rm *)");
        v.as_object_mut()?.remove("hooks");
    } else {
        // Validated prefixes hold no quote.
        let args: String = prefixes.iter().map(|p| format!(" '--allow={p}'")).collect();
        let command = &mut v["hooks"]["PreToolUse"][0]["hooks"][0]["command"];
        let with_args = command.as_str()?.strip_suffix(" || exit 2").map(|c| format!("{c}{args} || exit 2"))?;
        *command = json!(with_args);
    }
    serde_json::to_string_pretty(&v).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorkerProject;

    #[test]
    fn entries_name_a_tool() {
        for ok in ["dotenvx", "pnpm exec dotenvx", "dotenvx  run", "npx prisma", "node scripts/x.js", "./bin/tool"] {
            assert!(validate_entry(ok).is_ok(), "{ok}");
        }
        assert_eq!(validate_entry("  pnpm   exec dotenvx ").as_deref(), Ok("pnpm exec dotenvx"));
        for bad in [
            "", "  ", "bash", "sh -c", "/bin/bash", "pnpm", "pnpm exec", "pnpm dlx", "npx", "env", "sudo",
            "sudo ls", "git", "gh", "git status", "pnpm exec bash", "mise exec --", "nix develop -c", "node -e",
            "python3", "pnpm --filter web exec", "A=1 dotenvx", "dotenvx *", "dotenvx; rm", "a|b", "a $X",
            "a 'b'", "a (b)", "exec dotenvx",
        ] {
            assert!(validate_entry(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn config_check_scopes_entries_and_finds_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let mut cfg = crate::Config::default();
        cfg.projects.roots = vec![crate::ProjectRoot { path: dir.path().into(), label: String::new() }];
        cfg.worker.projects = [
            (repo.display().to_string(), WorkerProject { allow: vec!["pnpm  build".into()] }),
            ("/elsewhere".into(), WorkerProject { allow: vec!["pnpm".into()] }),
        ]
        .into();

        let all = check_config(&cfg, None, &[]);
        assert_eq!((all.ok.as_slice(), all.refused.len(), all.root), (&["pnpm build".to_string()][..], 1, None));
        let one = check_config(&cfg, Some(&repo), &[]);
        assert_eq!((one.refused.len(), one.root.as_deref()), (0, Some(dir.path())));
        assert_eq!(one.ok, ["pnpm build"]);
        let given = check_config(&cfg, None, &["pnpm exec".into(), "pnpm exec playwright".into()]);
        assert_eq!((given.ok.as_slice(), given.refused.len()), (&["pnpm exec playwright".to_string()][..], 1));
    }

    #[test]
    fn only_the_listed_project_gets_its_prefixes() {
        let (repo, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for d in [repo.path(), other.path()] {
            let ok = std::process::Command::new("git").arg("-C").arg(d).args(["init", "-q"]).status().unwrap();
            assert!(ok.success());
        }
        let with = |allow: &str| WorkerConfig {
            projects: [(repo.path().display().to_string(), WorkerProject { allow: vec![allow.into()] })].into(),
        };
        assert_eq!(project_allow(&with("dotenvx"), repo.path()).unwrap(), ["dotenvx"]);
        assert!(project_allow(&with("dotenvx"), other.path()).unwrap().is_empty());
        assert!(project_allow(&with("pnpm exec"), repo.path()).is_err(), "invalid entry refused");
        assert!(project_allow(&with("pnpm exec"), other.path()).is_ok(), "another project unaffected");
    }

    #[test]
    fn settings_take_prefixes_and_drop_the_hook_when_unguarded() {
        let base = crate::worker::worker_settings_json("feat/a", "main", "/w/t", "/k", "/h/cda-hook", false).unwrap();
        assert_eq!(customize_settings(base.clone(), &[], false).as_ref(), Some(&base));

        let prefixes = ["pnpm exec dotenvx".to_string()];
        let v: Value = serde_json::from_str(&customize_settings(base.clone(), &prefixes, false).unwrap()).unwrap();
        let allow = v["permissions"]["allow"].as_array().unwrap();
        assert!(allow.contains(&json!("Bash(pnpm exec dotenvx)")));
        assert!(allow.contains(&json!("Bash(pnpm exec dotenvx *)")));
        assert_eq!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "'/h/cda-hook' push-guard 'feat/a' 'main' '/w/t' '/k' '--allow=pnpm exec dotenvx' || exit 2"
        );

        let before: Value = serde_json::from_str(&base).unwrap();
        let free: Value = serde_json::from_str(&customize_settings(base, &[], true).unwrap()).unwrap();
        assert!(free.get("hooks").is_none(), "{free}");
        assert_eq!(free["permissions"]["deny"], before["permissions"]["deny"], "deny rules stay");
        let rm = json!("Bash(rm *)");
        assert!(before["permissions"]["allow"].as_array().unwrap().contains(&rm));
        let mut kept = before["permissions"]["allow"].as_array().unwrap().clone();
        kept.retain(|r| *r != rm);
        assert_eq!(free["permissions"]["allow"], json!(kept), "allow rules stay, but rm * (guarded only)");
    }
}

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
pub(crate) fn main_checkout(path: &Path) -> Option<PathBuf> {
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
    // A bad flake ref of the project refuses here too, so spawn and restore name it.
    projects_of(cfg, &root).flat_map(|p| &p.flake_refs).try_for_each(|r| validate_flake_ref(r))?;
    projects_of(cfg, &root).flat_map(|p| p.allow.iter().map(|e| validate_entry(e))).collect()
}

/// `github:|gitlab:|sourcehut:<owner>/<repo>[/<branch>]`: no query, fragment or local path.
pub fn validate_flake_ref(r: &str) -> Result<(), String> {
    let plain = |s: &str| {
        !s.is_empty() && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.~-".contains(c))
    };
    let parts = ["github:", "gitlab:", "sourcehut:"].iter().find_map(|s| r.strip_prefix(s));
    let ok = parts.is_some_and(|p| p.split('/').count() >= 2 && p.split('/').all(plain));
    ok.then_some(()).ok_or_else(|| {
        format!("[worker.projects] flake_refs entry {r:?} is not github:|gitlab:|sourcehut:<owner>/<repo>[/<branch>]")
    })
}

/// The flake refs of the project `path` belongs to ([`project_allow`] validates them).
pub(crate) fn project_flake_refs(cfg: &WorkerConfig, path: &Path) -> Vec<String> {
    let Some(root) = main_checkout(path).filter(|_| !cfg.projects.is_empty()) else {
        return Vec::new();
    };
    projects_of(cfg, &root).flat_map(|p| &p.flake_refs).filter(|r| validate_flake_ref(r).is_ok()).cloned().collect()
}

/// The `[worker.projects]` blocks naming the canonical main checkout `root`.
pub(crate) fn projects_of<'a>(cfg: &'a WorkerConfig, root: &'a Path) -> impl Iterator<Item = &'a crate::WorkerProject> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    cfg.projects
        .iter()
        .filter(move |(key, _)| crate::account::expand_tilde(key, home.clone()).canonicalize().is_ok_and(|k| k == root))
        .map(|(_, p)| p)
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
    let scoped: Vec<&crate::WorkerProject> = cfg
        .worker
        .projects
        .iter()
        .filter(|(key, _)| match project {
            Some(_) => main.is_some() && canonical(key) == main,
            None => extra.is_empty(),
        })
        .map(|(_, p)| p)
        .collect();
    let configured = scoped.iter().flat_map(|p| p.allow.iter());
    let mut out = ConfigCheck {
        refused: scoped.iter().flat_map(|p| &p.flake_refs).filter_map(|r| validate_flake_ref(r).err()).collect(),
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
/// passed to the guard) and the listed `flake_refs` (guard arguments only: the template
/// already allows `nix flake metadata|show`). Unchanged without either.
pub(crate) fn customize_settings(settings: String, prefixes: &[String], flake_refs: &[String]) -> Option<String> {
    if prefixes.is_empty() && flake_refs.is_empty() {
        return Some(settings);
    }
    let mut v: Value = serde_json::from_str(&settings).ok()?;
    let allow = v["permissions"]["allow"].as_array_mut()?;
    allow.extend(prefixes.iter().flat_map(|p| [json!(format!("Bash({p})")), json!(format!("Bash({p} *)"))]));
    // Validated prefixes and refs hold no quote.
    let args: String = prefixes
        .iter()
        .map(|p| format!(" '--allow={p}'"))
        .chain(flake_refs.iter().map(|r| format!(" '--flake-ref={r}'")))
        .collect();
    let command = &mut v["hooks"]["PreToolUse"][0]["hooks"][0]["command"];
    let with_args = command.as_str()?.strip_suffix(" || exit 2").map(|c| format!("{c}{args} || exit 2"))?;
    *command = json!(with_args);
    serde_json::to_string_pretty(&v).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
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
    fn flake_refs_name_a_forge_repo() {
        for ok in ["github:o/r", "gitlab:o/r/main", "sourcehut:~o/r"] {
            assert!(validate_flake_ref(ok).is_ok(), "{ok}");
        }
        for bad in ["", "github:o", "path:/x", ".", "git+ssh://h/r", "github:o/r?dir=x", "github:o/r#a", "github:o/..", "github:o/r'"] {
            assert!(validate_flake_ref(bad).is_err(), "{bad:?}");
        }
        let repo = tempfile::tempdir().unwrap();
        assert!(Command::new("git").arg("-C").arg(repo.path()).args(["init", "-q"]).status().unwrap().success());
        let with = |r: &str| WorkerConfig {
            projects: [(repo.path().display().to_string(), WorkerProject { flake_refs: vec![r.into()], ..Default::default() })].into(),
            ..Default::default()
        };
        assert_eq!(project_flake_refs(&with("github:o/r"), repo.path()), ["github:o/r"]);
        assert!(project_allow(&with("path:/x"), repo.path()).is_err(), "spawn names the bad ref");
        let cfg = crate::Config { worker: with("path:/x"), ..Default::default() };
        assert_eq!(check_config(&cfg, None, &[]).refused.len(), 1);
    }

    #[test]
    fn config_check_scopes_entries_and_finds_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let mut cfg = crate::Config::default();
        cfg.projects.roots = vec![crate::ProjectRoot { path: dir.path().into(), label: String::new() }];
        cfg.worker.projects = [
            (repo.display().to_string(), WorkerProject { allow: vec!["pnpm  build".into()], ..Default::default() }),
            ("/elsewhere".into(), WorkerProject { allow: vec!["pnpm".into()], ..Default::default() }),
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
            let ok = Command::new("git").arg("-C").arg(d).args(["init", "-q"]).status().unwrap();
            assert!(ok.success());
        }
        let with = |allow: &str| WorkerConfig {
            projects: [(repo.path().display().to_string(), WorkerProject { allow: vec![allow.into()], ..Default::default() })].into(),
            ..Default::default()
        };
        assert_eq!(project_allow(&with("dotenvx"), repo.path()).unwrap(), ["dotenvx"]);
        assert!(project_allow(&with("dotenvx"), other.path()).unwrap().is_empty());
        assert!(project_allow(&with("pnpm exec"), repo.path()).is_err(), "invalid entry refused");
        assert!(project_allow(&with("pnpm exec"), other.path()).is_ok(), "another project unaffected");
    }

    #[test]
    fn settings_take_the_opted_in_prefixes() {
        let base = crate::worker::worker_settings_json("feat/a", "main", "/w/t", "/k", "/h/cda-hook", false).unwrap();
        assert_eq!(customize_settings(base.clone(), &[], &[]).as_ref(), Some(&base));

        let refs = ["github:o/kit".to_string()];
        let v: Value = serde_json::from_str(&customize_settings(base.clone(), &[], &refs).unwrap()).unwrap();
        assert_eq!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "'/h/cda-hook' push-guard 'feat/a' 'main' '/w/t' '/k' '--flake-ref=github:o/kit' || exit 2"
        );

        let prefixes = ["pnpm exec dotenvx".to_string()];
        let v: Value = serde_json::from_str(&customize_settings(base, &prefixes, &[]).unwrap()).unwrap();
        let allow = v["permissions"]["allow"].as_array().unwrap();
        assert!(allow.contains(&json!("Bash(pnpm exec dotenvx)")));
        assert!(allow.contains(&json!("Bash(pnpm exec dotenvx *)")));
        assert_eq!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "'/h/cda-hook' push-guard 'feat/a' 'main' '/w/t' '/k' '--allow=pnpm exec dotenvx' || exit 2"
        );
    }
}

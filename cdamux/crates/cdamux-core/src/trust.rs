//! Worktree trust preflight (ADR-013 rule 6, #531): an agent must not start on a trust
//! prompt, and a worktree only inherits the trust of its source repo. mise and direnv trust
//! is only checked here (the owner or `cda.aitools.trust` grants it); Claude folder trust is
//! copied from the source repo to its own worktree. Same rules as orch.sh
//! `orch_trust_preflight`.

use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What [`check`] reads besides the two checkouts.
#[derive(Debug, Clone, Default)]
pub struct TrustEnv {
    /// `.claude.json` the agent will read ([`claude_config_file`]); `None`: not Claude.
    pub claude_config: Option<PathBuf>,
    /// Dirs worktrees are created in, besides `<source>/.orch/worktrees`.
    pub worktree_roots: Vec<PathBuf>,
    /// `PATH` searched for `mise` and `direnv`; a tool not found is not checked.
    pub path: Option<OsString>,
}

/// The Claude config file of a session: in `account_dir`, else in `$CLAUDE_CONFIG_DIR`,
/// else `~/.claude.json`.
pub fn claude_config_file(account_dir: Option<&Path>) -> Option<PathBuf> {
    account_dir
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .map(|d| d.join(".claude.json"))
}

/// Whether an agent may start in `worktree` (a checkout of `source`, or `source` itself).
/// May write the Claude trust entry of `worktree`. `Err` is one line naming what to add.
pub fn check(source: &Path, worktree: &Path, env: &TrustEnv) -> Result<(), String> {
    let real = |p: &Path| p.canonicalize().map_err(|e| format!("trust: cannot resolve {}: {e}", p.display()));
    let (source, worktree) = (real(source)?, real(worktree)?);
    let roots: Vec<PathBuf> = env.worktree_roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
    let both_have = |f: &str| source.join(f).is_file() && worktree.join(f).is_file();
    // The dirs a mise / direnv prefix list must name to cover this worktree. direnv
    // matches a prefix as a string, so its entries end with `/` (`slash`).
    let prefixes = |slash: &str| {
        let mut list = format!("\"{}{slash}\"", source.display());
        if !worktree.starts_with(&source) {
            let root = roots.iter().find(|r| worktree.starts_with(r)).map(PathBuf::as_path);
            let dir = root.or_else(|| worktree.parent()).unwrap_or(&worktree);
            list.push_str(&format!(", \"{}{slash}\"", dir.display()));
        }
        list
    };
    // The source must pass too: a prefix list may trust a whole worktrees dir, and a
    // worktree inherits trust, it does not get its own.
    let checkouts = [&source, &worktree];
    if both_have("mise.toml") {
        for dir in checkouts {
            let out = tool_output("mise", &["trust", "--show"], dir, env.path.as_deref());
            if out.is_some_and(|o| !o.is_some_and(|o| mise_trusted(&o))) {
                return Err(format!(
                    "trust: {}/mise.toml is not trusted by mise: add {} to trusted_config_paths under [settings] in ~/.config/mise/conf.d/cda-trusted.toml (or enable cda.aitools.trust)",
                    dir.display(),
                    prefixes("")
                ));
            }
        }
    }
    if both_have(".envrc") {
        for dir in checkouts {
            let out = tool_output("direnv", &["status"], dir, env.path.as_deref());
            if out.is_some_and(|o| !o.is_some_and(|o| direnv_allowed(&o))) {
                return Err(format!(
                    "trust: {}/.envrc is not allowed by direnv: add {} to prefix under [whitelist] in ~/.config/direnv/direnv.toml (or enable cda.aitools.trust)",
                    dir.display(),
                    prefixes("/")
                ));
            }
        }
    }
    match &env.claude_config {
        Some(config) => claude_trust(config, &source, &worktree, &roots),
        None => Ok(()),
    }
}

/// `None` when `tool` is not on `path`; `Some(None)` when it fails (counts as untrusted).
fn tool_output(tool: &str, args: &[&str], dir: &Path, path: Option<&std::ffi::OsStr>) -> Option<Option<String>> {
    let exe = std::env::split_paths(path?).map(|d| d.join(tool)).find(|p| p.is_file())?;
    let out = Command::new(exe).args(args).current_dir(dir).env("PWD", dir).output();
    Some(out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()))
}

/// `mise trust --show` prints `<dir>: trusted|untrusted` per config. Fail closed: some
/// config is reported trusted and none untrusted.
fn mise_trusted(out: &str) -> bool {
    let ends = |s: &str| out.lines().any(|l| l.trim_end().ends_with(s));
    ends(": trusted") && !ends(": untrusted")
}

/// `direnv status` prints `Found RC allowed <v>`: `0` (older direnv: `true`) is allowed.
fn direnv_allowed(out: &str) -> bool {
    out.lines()
        .find_map(|l| l.trim().strip_prefix("Found RC allowed "))
        .is_some_and(|v| matches!(v.trim(), "0" | "true"))
}

/// Absolute git common dir of the checkout at `dir`.
fn git_common_dir(dir: &Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim_end()).canonicalize().ok()
}

/// The config as JSON; an absent file is empty, anything unreadable or not an object is
/// refused (it is never overwritten).
fn read_config(config: &Path) -> Result<Value, String> {
    let text = match std::fs::read_to_string(config) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("trust: cannot read {}: {e}", config.display())),
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| format!("trust: {} is not a JSON object: fix it before starting a Claude agent", config.display()))
}

fn is_trusted(doc: &Value, dir: &Path) -> bool {
    doc["projects"][dir.to_string_lossy().as_ref()]["hasTrustDialogAccepted"].as_bool() == Some(true)
}

fn claude_trust(config: &Path, source: &Path, worktree: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let doc = read_config(config)?;
    if is_trusted(&doc, worktree) {
        return Ok(());
    }
    let manual = |dir: &Path| {
        format!(
            "set projects.\"{}\".hasTrustDialogAccepted = true in {} (or run claude there once and accept)",
            dir.display(),
            config.display()
        )
    };
    // `source` may itself be a worktree: the main checkout's trust counts too.
    let common = git_common_dir(source);
    let main = common.as_deref().filter(|c| c.ends_with(".git")).and_then(Path::parent);
    let sources: Vec<&Path> = std::iter::once(source).chain(main).collect();
    if !sources.iter().any(|s| is_trusted(&doc, s)) {
        return Err(format!("trust: {} is not a trusted Claude folder: {}", source.display(), manual(source)));
    }
    // Inherit only: a linked worktree of that repo, inside a worktree root.
    let under_root = sources
        .iter()
        .map(|s| s.join(".orch/worktrees"))
        .chain(roots.iter().cloned())
        .any(|r| worktree != r && worktree.starts_with(&r));
    // Its top directory, not some folder inside a checkout.
    let is_top = crate::worktree::git_toplevel(worktree).and_then(|t| t.canonicalize().ok()).as_deref() == Some(worktree);
    if !under_root || !is_top || common.is_none() || git_common_dir(worktree) != common {
        return Err(format!(
            "trust: {} is not a worktree of {} under a worktree root, so it inherits no Claude trust: {}",
            worktree.display(),
            source.display(),
            manual(worktree)
        ));
    }
    grant(config, worktree).map_err(|e| format!("trust: cannot update {}: {e}; {}", config.display(), manual(worktree)))
}

/// Set `projects.<worktree>.hasTrustDialogAccepted`, keeping every other key. Atomic
/// (temp + rename) on the file a symlinked config points to. The lock only orders cdamux
/// writers, and lives in the cdamux home: `<config>.lock` is Claude's own.
fn grant(config: &Path, worktree: &Path) -> Result<(), String> {
    let lock = crate::paths::cdamux_state_dir("locks").ok_or("no cdamux home")?.join("claude-config");
    let target = config.canonicalize().unwrap_or_else(|_| config.to_path_buf());
    crate::state::with_entity_lock(&lock, || {
        let invalid = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string());
        let mut doc = read_config(&target).map_err(|e| invalid(&e))?;
        let projects = doc
            .as_object_mut()
            .ok_or_else(|| invalid("not an object"))?
            .entry("projects")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("`projects` is not an object"))?;
        projects
            .entry(worktree.to_string_lossy().into_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("project entry is not an object"))?
            .insert("hasTrustDialogAccepted".into(), Value::Bool(true));
        crate::state::write_atomic(&target, serde_json::to_string_pretty(&doc)?.as_bytes())
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        repo: PathBuf,
        wt: PathBuf,
        config: PathBuf,
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    /// A repo with `files` committed and a linked worktree under `.orch/worktrees/w`.
    fn fixture(files: &[&str]) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        for f in files {
            fs::write(repo.join(f), "").unwrap();
            git(&repo, &["add", "-f", f]);
        }
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let wt = repo.join(".orch/worktrees/w");
        git(&repo, &["worktree", "add", "-q", "-b", "w", &wt.to_string_lossy()]);
        let config = root.join("claude.json");
        Fixture { _tmp: tmp, root, repo, wt, config }
    }

    fn trust(config: &Path, dir: &Path) -> Value {
        let doc = json!({
            "numStartups": 7,
            "projects": { dir.to_string_lossy(): { "hasTrustDialogAccepted": true, "allowedTools": [] } },
        });
        fs::write(config, doc.to_string()).unwrap();
        doc
    }

    fn claude_env(config: &Path) -> TrustEnv {
        TrustEnv { claude_config: Some(config.to_path_buf()), ..TrustEnv::default() }
    }

    /// A `PATH` dir whose `tool` prints `out`.
    fn fake_tool(root: &Path, tool: &str, out: &str) -> TrustEnv {
        let bin = root.join(format!("bin-{tool}"));
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("out"), out).unwrap();
        // Shell builtins only: PATH holds nothing but the fake.
        let script = format!("#!/bin/sh\nwhile IFS= read -r l; do echo \"$l\"; done <'{}'\n", bin.join("out").display());
        fs::write(bin.join(tool), script).unwrap();
        fs::set_permissions(bin.join(tool), fs::Permissions::from_mode(0o755)).unwrap();
        TrustEnv { path: Some(bin.into_os_string()), ..TrustEnv::default() }
    }

    #[test]
    fn claude_trust_is_inherited_from_a_trusted_source() {
        let _g = crate::paths::env_lock();
        let f = fixture(&[]);
        std::env::set_var("CDAMUX_HOME", f.root.join("home"));
        trust(&f.config, &f.repo);
        let got = check(&f.repo, &f.wt, &claude_env(&f.config));
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(got, Ok(()));
        let doc: Value = serde_json::from_str(&fs::read_to_string(&f.config).unwrap()).unwrap();
        assert!(is_trusted(&doc, &f.wt));
        assert!(is_trusted(&doc, &f.repo));
        assert_eq!(doc["numStartups"], 7, "unknown keys are kept");
        assert_eq!(doc["projects"][f.repo.to_string_lossy().as_ref()]["allowedTools"], json!([]));
    }

    #[test]
    fn claude_trust_is_never_minted() {
        let f = fixture(&[]);
        let env = claude_env(&f.config);
        // No config at all: refused, and still no config.
        let why = check(&f.repo, &f.wt, &env).unwrap_err();
        assert!(why.contains("hasTrustDialogAccepted") && why.contains(&*f.repo.to_string_lossy()), "{why}");
        assert!(!why.contains('\n'), "{why}");
        assert!(!f.config.exists());
        // Trusted source, but the target is outside its worktree roots.
        let outside = f.root.join("outside");
        git(&f.repo, &["worktree", "add", "-q", "-b", "o", &outside.to_string_lossy()]);
        // Inside a root, but not a worktree of that repo.
        let stranger = f.repo.join(".orch/worktrees/stranger");
        fs::create_dir(&stranger).unwrap();
        git(&stranger, &["init", "-q"]);
        // A folder inside a worktree is not a worktree.
        let sub = f.wt.join("sub");
        fs::create_dir(&sub).unwrap();
        let before = trust(&f.config, &f.repo).to_string();
        for target in [&outside, &stranger, &sub] {
            let why = check(&f.repo, target, &env).unwrap_err();
            assert!(why.contains("inherits no Claude trust"), "{why}");
        }
        assert_eq!(fs::read_to_string(&f.config).unwrap(), before, "nothing written");
        // A broken config is refused, never overwritten.
        fs::write(&f.config, "{ nope").unwrap();
        assert!(check(&f.repo, &f.wt, &env).unwrap_err().contains("not a JSON object"));
        assert_eq!(fs::read_to_string(&f.config).unwrap(), "{ nope");
    }

    #[test]
    fn a_configured_worktree_root_counts_and_a_symlinked_config_stays_a_link() {
        let _g = crate::paths::env_lock();
        let f = fixture(&[]);
        std::env::set_var("CDAMUX_HOME", f.root.join("home"));
        let wt = f.root.join("trees/r1/w");
        git(&f.repo, &["worktree", "add", "-q", "-b", "t", &wt.to_string_lossy()]);
        let real = f.root.join("real.json");
        trust(&real, &f.repo);
        std::os::unix::fs::symlink(&real, &f.config).unwrap();
        let env = TrustEnv { worktree_roots: vec![f.root.join("trees")], ..claude_env(&f.config) };
        let got = check(&f.repo, &wt, &env);
        std::env::remove_var("CDAMUX_HOME");
        assert_eq!(got, Ok(()));
        assert!(fs::symlink_metadata(&f.config).unwrap().file_type().is_symlink());
        assert!(is_trusted(&serde_json::from_str(&fs::read_to_string(&real).unwrap()).unwrap(), &wt));
    }

    #[test]
    fn mise_and_direnv_are_checked_only_when_the_repo_has_the_file() {
        let bare = fixture(&[]);
        let env = fake_tool(&bare.root, "mise", "/x: untrusted\n");
        assert_eq!(check(&bare.repo, &bare.wt, &env), Ok(()), "no mise.toml");

        let f = fixture(&["mise.toml", ".envrc"]);
        for (tool, file, good, bad) in [
            ("mise", "mise.toml", "~/repo: trusted\n", "~/repo: trusted\n~/repo/w: untrusted\n"),
            ("mise", "mise.toml", "~/repo: trusted\n", "something else\n"),
            ("direnv", ".envrc", "Found RC allowed 0\n", "Found RC allowed 1\n"),
            ("direnv", ".envrc", "Found RC allowed true\n", "Found RC allowed false\n"),
        ] {
            assert_eq!(check(&f.repo, &f.wt, &fake_tool(&f.root, tool, good)), Ok(()), "{tool} {good}");
            let why = check(&f.repo, &f.wt, &fake_tool(&f.root, tool, bad)).unwrap_err();
            let slash = if tool == "direnv" { "/" } else { "" };
            assert!(why.contains(file) && why.contains(&format!("\"{}{slash}\"", f.repo.display())), "{why}");
            assert!(!why.contains('\n'), "{why}");
        }
        // A trusted worktree of an untrusted source is refused: nothing to inherit.
        let env = fake_tool(&f.root, "mise", "");
        let script = format!(
            "#!/bin/sh\nif [ \"$PWD\" = '{}' ]; then echo 'x: untrusted'; else echo 'x: trusted'; fi\n",
            f.repo.display()
        );
        fs::write(f.root.join("bin-mise/mise"), script).unwrap();
        let why = check(&f.repo, &f.wt, &env).unwrap_err();
        assert!(why.contains(&format!("trust: {}/mise.toml", f.repo.display())), "{why}");
        assert_eq!(check(&f.repo, &f.wt, &TrustEnv::default()), Ok(()), "tools absent: not checked");
    }
}

//! Nix cache of a sandboxed worker (#1036, ADR-028 amendment 2026-12-23). `~/.cache/nix` is
//! unwritable in the sandbox, so a Nix project's worker gets a cache of its own in
//! `$CDAMUX_HOME/sandbox/<host>/nix-cache`: empty at spawn (`/nix/store` stays shared),
//! capped while it runs, removed by `worker kill` / `reap` / `clean`. A project opted in with
//! `default_nix_cache` in the host config writes `~/.cache/nix` instead.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::worker_sandbox::SandboxRun;
use crate::WorkerConfig;

/// Default of `[worker] nix_cache_max_mib`.
pub const DEFAULT_MAX_MIB: u64 = 2048;

const TRIM_EVERY: Duration = Duration::from_secs(60);

pub fn private_dir(sandbox: &Path) -> PathBuf {
    sandbox.join("nix-cache")
}

pub fn is_nix_project(checkout: &Path) -> bool {
    ["flake.nix", "shell.nix", "default.nix"].iter().any(|f| checkout.join(f).is_file())
}

/// Did the host config hand the project at `main` (its main checkout) the default cache?
pub fn uses_default(cfg: &WorkerConfig, main: &Path) -> bool {
    crate::worker_optin::projects_of(cfg, main).any(|p| p.default_nix_cache)
}

/// Cap of one private cache, in bytes (`0` = no cap).
pub fn max_bytes(cfg: &WorkerConfig) -> u64 {
    cfg.nix_cache_max_mib.unwrap_or(DEFAULT_MAX_MIB).saturating_mul(1024 * 1024)
}

/// Point `run` at a cache: the default one for an opted-in project (`main`), else a fresh
/// private one for a Nix checkout, else none. `None` when a dir cannot be prepared.
pub fn add_to_run(run: &mut SandboxRun, cfg: &WorkerConfig, main: Option<&Path>, home: Option<&Path>, sandbox: &Path) -> Option<()> {
    let private = private_dir(sandbox);
    // A host name is reused: never hand a worker what another one wrote.
    let _ = fs::remove_dir_all(&private);
    let dir = if main.is_some_and(|m| uses_default(cfg, m)) {
        let dir = home?.join(".cache/nix");
        fs::create_dir_all(&dir).ok()?;
        dir.canonicalize().ok()?
    } else if is_nix_project(&run.worktree) {
        crate::paths::create_private_dir(&private).ok()?;
        private
    } else {
        return Some(());
    };
    run.env.push(("NIX_CACHE_HOME".into(), dir.to_string_lossy().into_owned()));
    run.readable.push(dir.clone());
    run.writable.push(dir);
    Some(())
}

/// Empty `dir` (kept: it is a mount point of the running sandbox) when it weighs more than
/// `max` bytes; true when it did.
pub fn trim(dir: &Path, max: u64) -> bool {
    if max == 0 || crate::worktree_clean::dir_size(dir) <= max {
        return false;
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let _ = match e.file_type() {
            Ok(t) if t.is_dir() => fs::remove_dir_all(&path),
            _ => fs::remove_file(&path),
        };
    }
    true
}

/// Supervisor side: keep the private cache of this run under its cap.
pub fn watch(run: &SandboxRun, sandbox: &Path) {
    let dir = private_dir(sandbox);
    if !run.writable.contains(&dir) {
        return;
    }
    let max = max_bytes(&crate::load_config().map(|c| c.worker).unwrap_or_default());
    // `worker clean` may have removed it since spawn (dormant worker).
    let _ = crate::paths::create_private_dir(&dir);
    trim(&dir, max);
    std::thread::spawn(move || loop {
        std::thread::sleep(TRIM_EVERY);
        trim(&dir, max);
    });
}

/// Drop the private cache of the worker hosted in `host`.
pub fn remove(host: &str) {
    if let Some(dir) = crate::worker_sandbox::sandbox_dir(host) {
        let _ = fs::remove_dir_all(private_dir(&dir));
    }
}

/// Private caches under `sandboxes` whose host is not in `live`, with their size; removed
/// unless `dry_run`.
pub fn sweep(sandboxes: &Path, live: &[String], dry_run: bool) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    for e in fs::read_dir(sandboxes).into_iter().flatten().flatten() {
        let dir = private_dir(&e.path());
        if !dir.is_dir() || live.iter().any(|h| e.file_name() == h.as_str()) {
            continue;
        }
        let size = crate::worktree_clean::dir_size(&dir);
        if dry_run || fs::remove_dir_all(&dir).is_ok() {
            out.push((dir, size));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorkerProject;

    fn run(worktree: &Path) -> SandboxRun {
        SandboxRun {
            client: "claude".into(),
            worktree: worktree.into(),
            web: false,
            domains: Vec::new(),
            env: Vec::new(),
            key_file: None,
            key_env: None,
            read_only: Vec::new(),
            git_write: Vec::new(),
            git_read_only: Vec::new(),
            cda_hook: "/bin/cda-hook".into(),
            cdamux: "/bin/cdamux".into(),
            readable: Vec::new(),
            writable: Vec::new(),
        }
    }

    #[test]
    fn private_cache_for_nix_projects_default_only_when_opted_in() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let (wt, home, sandbox) = (root.join("wt"), root.join("home"), root.join("sb"));
        for d in [&wt, &home, &sandbox] {
            fs::create_dir(d).unwrap();
        }
        let mut cfg = WorkerConfig::default();
        let add = |cfg: &WorkerConfig| {
            let mut r = run(&wt);
            add_to_run(&mut r, cfg, Some(&wt), Some(&home), &sandbox).unwrap();
            r
        };
        assert!(add(&cfg).writable.is_empty() && !private_dir(&sandbox).exists(), "no flake, no cache");

        fs::write(wt.join("flake.nix"), "{}").unwrap();
        fs::create_dir_all(private_dir(&sandbox)).unwrap();
        fs::write(private_dir(&sandbox).join("left"), "x").unwrap();
        assert_eq!(add(&cfg).writable, [private_dir(&sandbox)]);
        assert!(!private_dir(&sandbox).join("left").exists() && !home.join(".cache/nix").exists());

        cfg.projects.insert(wt.display().to_string(), WorkerProject { default_nix_cache: true, ..Default::default() });
        let r = add(&cfg);
        assert_eq!(r.writable, [home.join(".cache/nix")]);
        assert_eq!(r.env, [("NIX_CACHE_HOME".to_string(), home.join(".cache/nix").display().to_string())]);
        assert!(!private_dir(&sandbox).exists());
    }

    #[test]
    fn cap_empties_the_cache_and_sweep_spares_live_hosts() {
        let t = tempfile::tempdir().unwrap();
        for host in ["c-live", "c-gone"] {
            let dir = private_dir(&t.path().join(host));
            fs::create_dir_all(dir.join("eval")).unwrap();
            fs::write(dir.join("eval/db"), vec![1u8; 64 * 1024]).unwrap();
        }
        let live = private_dir(&t.path().join("c-live"));
        assert!(!trim(&live, 0) && !trim(&live, 1 << 30) && live.join("eval/db").exists());
        assert!(trim(&live, 1024) && live.is_dir() && !live.join("eval").exists());

        let hosts = ["c-live".to_string()];
        assert_eq!(sweep(t.path(), &hosts, true).len(), 1);
        assert!(private_dir(&t.path().join("c-gone")).exists(), "dry run keeps it");
        let freed = sweep(t.path(), &hosts, false);
        assert!(freed.len() == 1 && freed[0].1 >= 64 * 1024, "{freed:?}");
        assert!(live.is_dir() && !private_dir(&t.path().join("c-gone")).exists());
    }
}

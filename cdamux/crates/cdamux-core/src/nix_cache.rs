//! Nix cache of a sandboxed worker (#1036, ADR-028 amendment 2026-12-23). `~/.cache/nix` is
//! unwritable in the sandbox, so a Nix project's worker gets a cache of its own in
//! `$CDAMUX_HOME/sandbox/<host>/nix-cache`: empty at spawn (`/nix/store` stays shared),
//! capped while it runs, removed by `worker kill` / `reap` / `clean`. A project opted in with
//! `default_nix_cache` in the host config writes `~/.cache/nix` instead.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::worker_sandbox::SandboxRun;
use crate::WorkerConfig;

/// Default of `[worker] nix_cache_max_mib`.
pub const DEFAULT_MAX_MIB: u64 = 2048;

const TRIM_EVERY: Duration = Duration::from_secs(60);
/// How long the run of a session that just ended may take to release its cache.
const RELEASE: Duration = Duration::from_secs(5);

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
    match reclaim(&private, RELEASE) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("cdamux: Nix cache {} is held by a running worker", private.display());
            return None;
        }
        Err(e) => {
            eprintln!("cdamux: cannot remove the old Nix cache {}: {e}", private.display());
            return None;
        }
    }
    let dir = if main.is_some_and(|m| uses_default(cfg, m)) {
        let dir = home?.join(".cache/nix");
        fs::create_dir_all(&dir).ok()?;
        dir.canonicalize().ok()?
    } else if is_nix_project(&run.worktree) {
        create_new(&private).ok()?;
        private
    } else {
        return Some(());
    };
    run.env.push(("NIX_CACHE_HOME".into(), dir.to_string_lossy().into_owned()));
    run.readable.push(dir.clone());
    run.writable.push(dir);
    Some(())
}

/// `mkdir` that fails when anything is already there (a link a surviving process made).
fn create_new(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(dir)
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Remove every entry of `dir`, going on past a failure and returning the first. No permission
/// is ever changed (a `chmod` follows a link a worker can swap in): a directory a worker locked
/// stays. `remove_dir_all` never follows a link, even one swapped in while it runs.
pub(crate) fn empty(dir: &Path) -> io::Result<()> {
    let mut first = Ok(());
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(t) if t.is_dir() => fs::remove_dir_all(&path),
            _ => fs::remove_file(&path),
        };
        if let Err(e) = removed {
            first = first.and(Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))));
        }
    }
    first
}

/// Remove whatever is at `path` (a link itself, never its target); missing is fine.
pub(crate) fn wipe(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if !m.is_dir() => fs::remove_file(path),
        Ok(_) => empty(path).and_then(|()| fs::remove_dir(path)),
    }
}

/// A held [`lock`]. Released by `LOCK_UN`, not only by closing: a process being forked by
/// another thread holds a duplicate of the descriptor until it execs, which would keep the lock.
pub struct CacheLock(fs::File);

impl Drop for CacheLock {
    fn drop(&mut self) {
        // SAFETY: plain flock(2) on a valid open fd.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// The lock of the private cache `private`, next to it where the worker cannot write. A run
/// holds it for its whole life, so a renamed session keeps its cache. `None`: still held.
fn lock(private: &Path, wait: Duration) -> io::Result<Option<CacheLock>> {
    let end = Instant::now() + wait;
    loop {
        match crate::state::try_entity_lock(private)? {
            None if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            got => return Ok(got.map(CacheLock)),
        }
    }
}

/// [`wipe`] the private cache unless a run holds it (`Ok(false)` after `wait`).
fn reclaim(private: &Path, wait: Duration) -> io::Result<bool> {
    if fs::symlink_metadata(private).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Ok(true);
    }
    let Some(_lock) = lock(private, wait)? else { return Ok(false) };
    wipe(private).map(|()| true)
}

/// Must a new worker avoid the host name `host`? Yes while a run holds its cache, or when what
/// a worker left there cannot be removed.
pub fn name_taken(host: &str) -> bool {
    let Some(dir) = crate::worker_sandbox::sandbox_dir(host).map(|d| private_dir(&d)) else {
        return false;
    };
    reclaim(&dir, Duration::ZERO).map_or_else(
        |e| {
            eprintln!("cdamux: host {host} not reused, its Nix cache {} stays: {e}", dir.display());
            true
        },
        |free| !free,
    )
}

/// Bytes under `root`, links not followed; `None` when a part cannot be listed, so cannot be
/// counted. What vanishes during the walk is skipped: the cache is in use.
fn counted_size(root: &Path) -> Option<u64> {
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let meta = match fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) if gone(&e) => continue,
            Err(_) => return None,
        };
        total += meta.blocks() * 512;
        if meta.is_dir() {
            match fs::read_dir(&p) {
                Ok(rd) => stack.extend(rd.flatten().map(|e| e.path())),
                Err(e) if gone(&e) => {}
                Err(_) => return None,
            }
        }
    }
    Some(total)
}

/// Empty `dir` (kept: it is a mount point of the running sandbox) when it weighs more than
/// `max` bytes, or cannot be counted. `Ok(true)` when emptied; `Err` when something could not
/// be removed.
pub fn trim(dir: &Path, max: u64) -> Result<bool, String> {
    if max == 0 || !is_real_dir(dir) || counted_size(dir).is_some_and(|n| n <= max) {
        return Ok(false);
    }
    empty(dir).map(|()| true).map_err(|e| format!("{} over its cap and not emptied: {e}", dir.display()))
}

/// [`trim`], saying each new failure once (the pane shows the client).
fn trim_and_report(dir: &Path, max: u64, last: &mut Option<String>) {
    let error = trim(dir, max).err();
    if let Some(e) = error.as_ref().filter(|e| last.as_ref() != Some(e)) {
        eprintln!("cdamux: Nix cache {e}");
    }
    *last = error;
}

/// Supervisor side: keep the private cache of this run under its cap. An error stops the run:
/// anything but a directory at its place would move the write set elsewhere. Keep the returned
/// lock for as long as the run lasts.
pub fn watch(run: &SandboxRun, sandbox: &Path) -> Result<Option<CacheLock>, String> {
    let dir = private_dir(sandbox);
    if !run.writable.contains(&dir) {
        return Ok(None);
    }
    // Taken before the directory is looked at: a `worker clean` may be removing it.
    let held = lock(&dir, Duration::from_secs(60))
        .map_err(|e| format!("Nix cache {}: {e}", dir.display()))?
        .ok_or_else(|| format!("Nix cache {} is held by another run", dir.display()))?;
    // `worker clean` may have removed it since spawn (dormant worker).
    if !is_real_dir(&dir) {
        create_new(&dir).map_err(|e| format!("Nix cache {}: {e}", dir.display()))?;
    }
    let max = max_bytes(&crate::load_config().map(|c| c.worker).unwrap_or_default());
    let mut last = None;
    trim_and_report(&dir, max, &mut last);
    std::thread::spawn(move || loop {
        std::thread::sleep(TRIM_EVERY);
        trim_and_report(&dir, max, &mut last);
    });
    Ok(Some(held))
}

/// Drop the private cache of the worker hosted in `host`.
pub fn remove(host: &str) {
    if let Some(dir) = crate::worker_sandbox::sandbox_dir(host).map(|d| private_dir(&d)) {
        // The run of the killed session releases its lock as it exits.
        match reclaim(&dir, RELEASE) {
            Ok(true) => {}
            Ok(false) => eprintln!("cdamux: Nix cache {} not removed: a run still holds it", dir.display()),
            Err(e) => eprintln!("cdamux: Nix cache {} not removed: {e}", dir.display()),
        }
    }
}

/// One private cache [`sweep`] handled.
#[derive(Debug)]
pub struct Swept {
    pub dir: PathBuf,
    pub bytes: u64,
    /// Why it is still there.
    pub error: Option<String>,
}

/// Private caches under `sandboxes` of no live worker (host not in `live`, and no run holds the
/// lock: a renamed session); removed unless `dry_run`.
pub fn sweep(sandboxes: &Path, live: &[String], dry_run: bool) -> Vec<Swept> {
    let mut out = Vec::new();
    for e in fs::read_dir(sandboxes).into_iter().flatten().flatten() {
        let dir = private_dir(&e.path());
        if fs::symlink_metadata(&dir).is_err() || live.iter().any(|h| e.file_name() == h.as_str()) {
            continue;
        }
        // Held until the removal is done, so no run starts on a cache being removed.
        let held = lock(&dir, Duration::ZERO);
        if matches!(held, Ok(None)) {
            continue;
        }
        let bytes = crate::worktree_clean::dir_size(&dir);
        let error = match held {
            Err(e) => Some(e.to_string()),
            Ok(_) if dry_run => None,
            Ok(_) => wipe(&dir).err().map(|e| e.to_string()),
        };
        out.push(Swept { dir, bytes, error });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorkerProject;
    use std::os::unix::fs::PermissionsExt;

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
        assert!(trim(&live, 0) == Ok(false) && trim(&live, 1 << 30) == Ok(false) && live.join("eval/db").exists());
        assert!(trim(&live, 1024) == Ok(true) && live.is_dir() && !live.join("eval").exists());

        let hosts = ["c-live".to_string()];
        assert_eq!(sweep(t.path(), &hosts, true).len(), 1);
        assert!(private_dir(&t.path().join("c-gone")).exists(), "dry run keeps it");
        let freed = sweep(t.path(), &hosts, false);
        assert!(freed.len() == 1 && freed[0].bytes >= 64 * 1024 && freed[0].error.is_none(), "{freed:?}");
        assert!(live.is_dir() && !private_dir(&t.path().join("c-gone")).exists());
    }

    #[test]
    fn sweep_spares_a_renamed_worker_whose_run_holds_the_cache() {
        let t = tempfile::tempdir().unwrap();
        // Spawned as `c-old`, its session since renamed: only the lock still says it lives.
        let dir = private_dir(&t.path().join("c-old"));
        fs::create_dir_all(&dir).unwrap();
        let mut r = run(t.path());
        r.writable.push(dir.clone());
        let held = watch(&r, &t.path().join("c-old")).unwrap();
        let renamed = ["c-new".to_string()];
        assert!(sweep(t.path(), &renamed, false).is_empty() && dir.is_dir());
        assert_eq!(reclaim(&dir, Duration::ZERO).ok(), Some(false), "name not reused");
        // A fork elsewhere in the process holds such a duplicate until it execs: the release
        // must not wait for it.
        let _inherited = held.as_ref().map(|l| l.0.try_clone().unwrap());
        drop(held);
        assert_eq!(sweep(t.path(), &renamed, false).len(), 1);
        assert!(!dir.exists());
    }

    #[test]
    fn a_locked_leftover_keeps_its_host_name_taken() {
        let t = crate::paths::TempHome::new();
        let sandbox = crate::worker_sandbox::sandbox_dir("c-locked").unwrap();
        let eval = private_dir(&sandbox).join("eval");
        fs::create_dir_all(&eval).unwrap();
        fs::write(eval.join("db"), "x").unwrap();
        fs::set_permissions(&eval, fs::Permissions::from_mode(0o500)).unwrap();
        assert!(name_taken("c-locked") && eval.join("db").exists() && !name_taken("c-free"));
        fs::set_permissions(&eval, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!name_taken("c-locked") && !private_dir(&sandbox).exists());
        drop(t);
    }

    #[test]
    fn a_hostile_leftover_is_removed_and_never_followed() {
        let t = tempfile::tempdir().unwrap();
        let (dir, outside) = (t.path().join("nix-cache"), t.path().join("outside"));
        fs::create_dir_all(dir.join("eval/deep")).unwrap();
        fs::write(dir.join("eval/deep/db"), vec![1u8; 64 * 1024]).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("eval/link")).unwrap();
        let chmod = |p: &Path, m: u32| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        // Live worker: what cannot be listed counts as over the cap and is reported; no chmod.
        chmod(&dir, 0o300);
        assert!(trim(&dir, 1 << 30).is_err() && mode(&dir) == 0o300);
        chmod(&dir, 0o700);
        fs::write(dir.join("big"), "x").unwrap();
        chmod(&dir.join("eval"), 0o000);
        assert!(trim(&dir, 1 << 30).is_err() && !dir.join("big").exists());
        // Dead worker: still no chmod. The locked directory stays and is said; the rest goes.
        fs::write(dir.join("big"), "x").unwrap();
        assert!(wipe(&dir).is_err() && !dir.join("big").exists());
        assert_eq!(mode(&dir.join("eval")), 0);
        chmod(&dir.join("eval"), 0o700);
        wipe(&dir).unwrap();
        assert!(!dir.exists());
        // A link where the cache goes: removed itself, and `create_new` refuses to go through.
        std::os::unix::fs::symlink(&outside, &dir).unwrap();
        assert!(create_new(&dir).is_err() && trim(&dir, 1) == Ok(false));
        wipe(&dir).unwrap();
        assert!(fs::symlink_metadata(&dir).is_err() && outside.join("keep").exists());
    }
}

//! Run lock and merge lock (ADR-032), same files and holder format as `orch.sh`
//! (`lib/lock.sh`), so a bash run and a Rust run exclude each other during the transition.
//!
//! - Run lock: `<repo>/.orch/orch.lock`, `flock(2)` the kernel drops with the holder;
//!   `<lock>.run` holds the run id. Without `flock(1)` on PATH (stock macOS) `orch.sh` falls
//!   back to `<lock>.d/{pid,run}` (atomic mkdir, dead-pid takeover); this module picks the
//!   same mode so both sides look at the same file.
//! - Merge lock: `<repo>/.orch/merge.lock`, `flock(2)`, bounded wait.
//!
//! Every transition is a `lock` event (fail-open). The lock fd is `O_CLOEXEC` (std's
//! default), so a spawned agent never keeps the lock after the holder releases it (#550).

use crate::log::{self, NewEvent};
use serde_json::json;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `orch.sh` exits 75 (`EX_TEMPFAIL`) when the run lock is held.
pub const EXIT_LOCK_HELD: u8 = 75;
const MERGE_WAIT_POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockName {
    Run,
    Merge,
}

impl LockName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Merge => "merge",
        }
    }
}

/// How the run lock is taken: the kernel lock, or the mkdir + pid fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockMode {
    Flock,
    Mkdir,
}

impl LockMode {
    /// What `orch.sh` picks: `flock` when `flock(1)` is on PATH.
    pub fn detect() -> Self {
        let found = std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("flock").is_file()));
        if found { Self::Flock } else { Self::Mkdir }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LockError {
    /// Held by another run (`orch.sh` exits 75). `run_id` is `unknown` when the file is gone.
    Held { run_id: String, path: PathBuf, holder: String },
    /// The merge lock stayed held for the whole bounded wait.
    MergeTimeout { path: PathBuf, waited: Duration },
    Io(String),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Held { run_id, path, holder } => {
                write!(f, "orch: lock held by run {run_id} ({}){holder}", path.display())
            }
            Self::MergeTimeout { path, waited } => {
                write!(f, "orch: merge lock {} still held after {}s", path.display(), waited.as_secs())
            }
            Self::Io(e) => write!(f, "orch: lock: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

impl From<io::Error> for LockError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// A held lock; released on [`Lock::release`] or drop.
#[derive(Debug)]
pub struct Lock {
    name: LockName,
    path: PathBuf,
    run_id: String,
    // flock mode: the open fd that owns the kernel lock.
    file: Option<File>,
    // mkdir mode: the `<lock>.d` directory.
    dir: Option<PathBuf>,
}

impl Lock {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Unlock, close, emit `release`. Safe to call twice.
    pub fn release(&mut self) {
        let held = self.file.is_some() || self.dir.is_some();
        if let Some(f) = self.file.take() {
            // Unlock before close: a forked child holding a copy of the fd would keep the lock.
            // SAFETY: plain flock(2) on a valid open fd.
            unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_UN) };
        }
        if let Some(d) = self.dir.take() {
            let _ = fs::remove_file(d.join("pid"));
            let _ = fs::remove_file(d.join("run"));
            let _ = fs::remove_dir(&d);
        }
        if held {
            emit(self.name, "release", &self.path, &self.run_id, "");
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.release();
    }
}

fn emit(name: LockName, action: &str, path: &Path, run_id: &str, holder: &str) {
    let mut ev = NewEvent::new(
        "lock",
        json!({
            "name": name.as_str(), "action": action,
            "path": path.display().to_string(), "holder": holder,
        }),
    );
    if run_id != "unknown" && !run_id.is_empty() {
        ev.run = Some(run_id.to_string());
    }
    let _ = log::emit(ev);
}

fn try_flock(f: &File) -> io::Result<bool> {
    // SAFETY: plain flock(2) on a valid open fd.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EWOULDBLOCK) { Ok(false) } else { Err(e) }
}

pub(crate) fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence; EPERM means alive but not ours.
    unsafe { libc::kill(pid, 0) == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `" holder pid N: <command>"` of a process that has `lock` open (Linux `/proc`), marked
/// `(not an orch.sh)` when none is one (a leftover child of a finished run, #550).
/// Empty without `/proc` or when no holder is visible. Same format as `_orch_lock_holder`.
pub fn holder_of(lock: &Path) -> String {
    let Ok(target) = fs::canonicalize(lock) else { return String::new() };
    let Ok(procs) = fs::read_dir("/proc") else { return String::new() };
    let mut pids: Vec<u32> = procs
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    let me = std::process::id();
    let mut pick: Option<(u32, String)> = None;
    let mut note = " (not an orch.sh)";
    for pid in pids {
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
        if !fds.flatten().any(|fd| fs::read_link(fd.path()).is_ok_and(|l| l == target)) {
            continue;
        }
        let Ok(raw) = fs::read(format!("/proc/{pid}/cmdline")) else { continue };
        let cmd = String::from_utf8_lossy(&raw).replace('\0', " ");
        if cmd.trim().is_empty() || (pid == me && pick.is_some()) {
            continue;
        }
        if pick.is_none() {
            pick = Some((pid, cmd.clone()));
        }
        if cmd.contains("orch.sh") {
            pick = Some((pid, cmd));
            note = "";
            break;
        }
    }
    match pick {
        Some((pid, cmd)) => {
            let cmd: String = cmd.trim_end().chars().take(160).collect();
            format!(" holder pid {pid}{note}: {cmd}")
        }
        None => String::new(),
    }
}

fn refuse(name: LockName, path: &Path, run_id: String, holder: String) -> LockError {
    emit(name, "refuse", path, &run_id, &holder);
    LockError::Held { run_id, path: path.to_path_buf(), holder }
}

/// Take the per-repo run lock `<repo>/.orch/orch.lock` for run `run_id` (`orch_acquire_lock`).
/// A held lock is [`LockError::Held`] (the caller exits [`EXIT_LOCK_HELD`]) naming the
/// holder's run id.
pub fn acquire_run(repo: &Path, run_id: &str) -> Result<Lock, LockError> {
    acquire_run_at(&repo.join(".orch/orch.lock"), run_id, LockMode::detect())
}

/// [`acquire_run`] on an explicit lock file (`orch-auto` uses `auto.lock`) and mode.
pub fn acquire_run_at(lock: &Path, run_id: &str, mode: LockMode) -> Result<Lock, LockError> {
    if let Some(parent) = lock.parent() {
        fs::create_dir_all(parent)?;
    }
    let run_id = if run_id.is_empty() { "unknown" } else { run_id };
    match mode {
        LockMode::Flock => acquire_flock(lock, run_id),
        LockMode::Mkdir => acquire_mkdir(lock, run_id),
    }
}

fn run_file(lock: &Path) -> PathBuf {
    let mut s = lock.as_os_str().to_owned();
    s.push(".run");
    PathBuf::from(s)
}

fn acquire_flock(lock: &Path, run_id: &str) -> Result<Lock, LockError> {
    // No truncate, as the holder reads `.run`, not this file; std opens with O_CLOEXEC.
    let file = OpenOptions::new().create(true).write(true).truncate(false).open(lock)?;
    if !try_flock(&file)? {
        let holder_run = read_trim(&run_file(lock)).unwrap_or_else(|| "unknown".into());
        // Close our copy first so the holder scan does not find this process.
        drop(file);
        return Err(refuse(LockName::Run, lock, holder_run, holder_of(lock)));
    }
    fs::write(run_file(lock), format!("{run_id}\n"))?;
    emit(LockName::Run, "acquire", lock, run_id, "");
    Ok(Lock { name: LockName::Run, path: lock.to_path_buf(), run_id: run_id.into(), file: Some(file), dir: None })
}

fn acquire_mkdir(lock: &Path, run_id: &str) -> Result<Lock, LockError> {
    let mut s = lock.as_os_str().to_owned();
    s.push(".d");
    let dir = PathBuf::from(s);
    if fs::create_dir(&dir).is_err() {
        let owner = read_trim(&dir.join("pid"));
        let live = match owner.as_deref().map(str::parse::<i32>) {
            // No pid yet: the owner is between mkdir and its pid write, so it is held.
            None => true,
            Some(Ok(pid)) => pid_alive(pid),
            Some(Err(_)) => true,
        };
        if live {
            let run = read_trim(&dir.join("run")).unwrap_or_else(|| "unknown".into());
            return Err(refuse(LockName::Run, &dir, run, owner.map(|p| format!(" holder pid {p}")).unwrap_or_default()));
        }
        eprintln!("orch: taking over stale lock {} (pid {} is gone)", dir.display(), owner.unwrap_or_default());
        // shortcut: two runners racing on the same stale lock can both win, as in lib/lock.sh.
        let _ = fs::remove_dir_all(&dir);
        if fs::create_dir(&dir).is_err() {
            return Err(refuse(LockName::Run, &dir, "unknown".into(), String::new()));
        }
    }
    fs::write(dir.join("pid"), format!("{}\n", std::process::id()))?;
    fs::write(dir.join("run"), format!("{run_id}\n"))?;
    emit(LockName::Run, "acquire", &dir, run_id, "");
    Ok(Lock { name: LockName::Run, path: dir.clone(), run_id: run_id.into(), file: None, dir: Some(dir) })
}

/// Default merge-lock wait: `ORCH_MERGE_LOCK_WAIT`, else `ORCH_CI_TIMEOUT` (1800) + 900 seconds.
pub fn merge_wait_from_env() -> Duration {
    let num = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<u64>().ok());
    Duration::from_secs(num("ORCH_MERGE_LOCK_WAIT").unwrap_or_else(|| num("ORCH_CI_TIMEOUT").unwrap_or(1800) + 900))
}

/// Take `<repo>/.orch/merge.lock` (`orch_merge_lock_acquire`), waiting up to `wait`.
/// Sibling workers, other runs and manual merges merge one at a time.
pub fn acquire_merge(repo: &Path, run_id: &str, wait: Duration) -> Result<Lock, LockError> {
    let lock = repo.join(".orch/merge.lock");
    fs::create_dir_all(repo.join(".orch"))?;
    let file = OpenOptions::new().create(true).append(true).open(&lock)?;
    let start = Instant::now();
    let mut waited = false;
    loop {
        if try_flock(&file)? {
            emit(LockName::Merge, "acquire", &lock, run_id, "");
            return Ok(Lock {
                name: LockName::Merge, path: lock, run_id: run_id.into(), file: Some(file), dir: None,
            });
        }
        if !waited {
            waited = true;
            emit(LockName::Merge, "wait", &lock, run_id, &holder_of(&lock));
        }
        if start.elapsed() >= wait {
            let holder = holder_of(&lock);
            emit(LockName::Merge, "refuse", &lock, run_id, &holder);
            return Err(LockError::MergeTimeout { path: lock, waited: start.elapsed() });
        }
        std::thread::sleep(MERGE_WAIT_POLL.min(wait.saturating_sub(start.elapsed())).max(Duration::from_millis(1)));
    }
}

/// Write the holder's run id like `orch.sh` does (`printf '%s\n' "$run" >"$lock.run"`); test helper.
#[cfg(test)]
fn write_run(lock: &Path, run: &str) {
    fs::write(run_file(lock), format!("{run}\n")).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::log::log_dir;
    use crate::paths::TempHome;
    use std::process::Stdio;

    fn events(name_filter: &str) -> Vec<serde_json::Value> {
        let dir = log_dir().unwrap();
        let mut out = vec![];
        for seg in crate::log::sealed_segments(&dir).into_iter().chain([dir.join("events.jsonl")]) {
            for l in fs::read_to_string(seg).unwrap_or_default().lines() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
                    if v["type"] == "lock" && v["data"]["name"] == name_filter {
                        out.push(v);
                    }
                }
            }
        }
        out
    }

    fn lib_lock() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../skills/core/cda-dev/scripts/lib/lock.sh")
    }

    fn have(bin: &str) -> bool {
        Command::new("sh").args(["-c", &format!("command -v {bin}")]).output().is_ok_and(|o| o.status.success())
    }

    #[test]
    fn flock_refuses_second_holder_with_run_id_and_releases() {
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let mut a = acquire_run_at(&repo.path().join(".orch/orch.lock"), "run-a", LockMode::Flock).unwrap();
        let err = acquire_run_at(&repo.path().join(".orch/orch.lock"), "run-b", LockMode::Flock).unwrap_err();
        match &err {
            LockError::Held { run_id, .. } => assert_eq!(run_id, "run-a"),
            e => panic!("{e}"),
        }
        assert!(err.to_string().starts_with("orch: lock held by run run-a ("));
        a.release();
        acquire_run_at(&repo.path().join(".orch/orch.lock"), "run-b", LockMode::Flock).unwrap();
        let actions: Vec<_> = events("run").iter().map(|v| v["data"]["action"].as_str().unwrap().to_string()).collect();
        assert_eq!(actions, ["acquire", "refuse", "release", "acquire", "release"]);
        let refuse = &events("run")[1];
        assert_eq!(refuse["data"]["path"], repo.path().join(".orch/orch.lock").display().to_string());
    }

    #[test]
    fn mkdir_takes_over_dead_pid_not_live_one() {
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let lock = repo.path().join(".orch/orch.lock");
        let dir = repo.path().join(".orch/orch.lock.d");
        fs::create_dir_all(&dir).unwrap();
        let mut dead = Command::new("true").spawn().unwrap();
        dead.wait().unwrap();
        fs::write(dir.join("pid"), format!("{}\n", dead.id())).unwrap();
        let l = acquire_run_at(&lock, "r1", LockMode::Mkdir).unwrap();
        assert_eq!(read_trim(&dir.join("pid")).unwrap(), std::process::id().to_string());
        drop(l);
        assert!(!dir.exists());

        let mut live = Command::new("sleep").arg("30").spawn().unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pid"), format!("{}\n", live.id())).unwrap();
        fs::write(dir.join("run"), "20261123T000000Z\n").unwrap();
        let err = acquire_run_at(&lock, "r2", LockMode::Mkdir).unwrap_err();
        live.kill().unwrap();
        live.wait().unwrap();
        assert!(matches!(&err, LockError::Held { run_id, .. } if run_id == "20261123T000000Z"));
        assert_eq!(read_trim(&dir.join("pid")).unwrap(), live.id().to_string());
    }

    #[test]
    fn rust_flock_holder_blocks_bash_holder() {
        if !have("flock") {
            return;
        }
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let lock = repo.path().join(".orch/orch.lock");
        let _a = acquire_run_at(&lock, "rust-run", LockMode::Flock).unwrap();
        let out = Command::new("bash")
            .args(["-c", "source \"$1\"; ORCH_REPO=\"$2\"; orch_acquire_lock", "_"])
            .arg(lib_lock())
            .arg(repo.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(75));
        assert!(String::from_utf8_lossy(&out.stderr).contains("lock held by run rust-run"));
    }

    #[test]
    fn bash_flock_holder_blocks_rust_holder() {
        if !have("perl") {
            return;
        }
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let lock = repo.path().join(".orch/orch.lock");
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        write_run(&lock, "bash-run");
        // perl flock(2) is what flock(1) does: same kernel lock as orch.sh's fd 8.
        let mut holder = Command::new("perl")
            .args(["-MFcntl=:flock", "-e", "$|=1; open(F,'>',$ARGV[0]); flock(F,LOCK_EX); print qq(ok\\n); sleep 30;"])
            .arg(&lock)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(holder.stdout.take().unwrap()), &mut line).unwrap();
        let err = acquire_run_at(&lock, "rust-run", LockMode::Flock).unwrap_err();
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert!(matches!(&err, LockError::Held { run_id, .. } if run_id == "bash-run"), "{err}");
    }

    #[test]
    fn rust_and_bash_exclude_each_other_in_mkdir_mode() {
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let lock = repo.path().join(".orch/orch.lock");
        // Bash with flock hidden from PATH uses the same mkdir fallback. A private
        // bin dir, as /usr/bin:/bin holds no bash on NixOS and may hold flock elsewhere.
        let bin = tempfile::tempdir().unwrap();
        for tool in ["bash", "cat", "mkdir", "rm", "rmdir", "sleep"] {
            let out = Command::new("sh").args(["-c", &format!("command -v {tool}")]).output().unwrap();
            let path = String::from_utf8(out.stdout).unwrap();
            std::os::unix::fs::symlink(path.trim(), bin.path().join(tool)).unwrap();
        }
        let bash = |script: &str| {
            Command::new("bash")
                .args(["-c", script, "_"])
                .arg(lib_lock())
                .arg(repo.path())
                .env("PATH", bin.path())
                .env_remove("BASH_ENV")
                .output()
                .unwrap()
        };
        // Rust holder blocks bash.
        let a = acquire_run_at(&lock, "rust-run", LockMode::Mkdir).unwrap();
        let out = bash("source \"$1\"; ORCH_REPO=\"$2\"; orch_acquire_lock");
        assert_eq!(out.status.code(), Some(75), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stderr).contains("lock held by run rust-run"));
        drop(a);
        // Bash holder blocks Rust: hold it from a background bash for the check.
        let mut holder = Command::new("bash")
            .args(["-c", "source \"$1\"; ORCH_REPO=\"$2\"; ORCH_RUN_ID=bash-run; orch_acquire_lock; echo ok; sleep 30", "_"])
            .arg(lib_lock())
            .arg(repo.path())
            .env("PATH", bin.path())
            .env_remove("BASH_ENV")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(holder.stdout.take().unwrap()), &mut line).unwrap();
        let err = acquire_run_at(&lock, "rust-run", LockMode::Mkdir).unwrap_err();
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert!(matches!(&err, LockError::Held { run_id, .. } if run_id == "bash-run"), "{err}");
    }

    #[test]
    fn lock_fd_is_not_inherited_by_children() {
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let lock = repo.path().join(".orch/orch.lock");
        let mut a = acquire_run_at(&lock, "r", LockMode::Flock).unwrap();
        // A long-lived child spawned while the lock is held (like `cdamux msg wake`).
        let mut child = Command::new("sleep").arg("30").stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
        a.release();
        let again = acquire_run_at(&lock, "r2", LockMode::Flock);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(again.is_ok(), "child kept the lock fd open");
    }

    #[test]
    fn merge_lock_waits_then_times_out_and_logs() {
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let a = acquire_merge(repo.path(), "r1", Duration::from_secs(1)).unwrap();
        let t = Instant::now();
        let err = acquire_merge(repo.path(), "r2", Duration::from_millis(300)).unwrap_err();
        assert!(matches!(err, LockError::MergeTimeout { .. }));
        assert!(t.elapsed() >= Duration::from_millis(300));
        drop(a);
        acquire_merge(repo.path(), "r2", Duration::from_secs(1)).unwrap();
        let actions: Vec<_> = events("merge").iter().map(|v| v["data"]["action"].as_str().unwrap().to_string()).collect();
        assert_eq!(actions, ["acquire", "wait", "refuse", "release", "acquire", "release"]);
    }

    #[test]
    fn merge_lock_excludes_a_perl_holder() {
        if !have("perl") {
            return;
        }
        let _home = TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        let lock = repo.path().join(".orch/merge.lock");
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        let mut holder = Command::new("perl")
            .args(["-MFcntl=:flock", "-e", "$|=1; open(F,'>>',$ARGV[0]); flock(F,LOCK_EX); print qq(ok\\n); sleep 30;"])
            .arg(&lock)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(holder.stdout.take().unwrap()), &mut line).unwrap();
        let err = acquire_merge(repo.path(), "r", Duration::from_millis(200));
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert!(matches!(err, Err(LockError::MergeTimeout { .. })), "{err:?} line={line:?}");
        // Holder gone: the kernel dropped its lock.
        assert!(acquire_merge(repo.path(), "r", Duration::from_secs(2)).is_ok());
    }

    #[test]
    fn merge_wait_defaults_to_ci_timeout_plus_900() {
        let _g = crate::paths::env_lock();
        std::env::remove_var("ORCH_MERGE_LOCK_WAIT");
        std::env::remove_var("ORCH_CI_TIMEOUT");
        assert_eq!(merge_wait_from_env(), Duration::from_secs(2700));
        std::env::set_var("ORCH_CI_TIMEOUT", "100");
        assert_eq!(merge_wait_from_env(), Duration::from_secs(1000));
        std::env::set_var("ORCH_MERGE_LOCK_WAIT", "7");
        assert_eq!(merge_wait_from_env(), Duration::from_secs(7));
        std::env::remove_var("ORCH_MERGE_LOCK_WAIT");
        std::env::remove_var("ORCH_CI_TIMEOUT");
    }
}

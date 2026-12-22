//! State and config path resolution (ADR-011 §2).

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::hermetic::session_vars;

/// `$CDAMUX_HOME`, else `${XDG_STATE_HOME:-~/.local/state}/cdamux`.
/// `None` when neither `CDAMUX_HOME`, `XDG_STATE_HOME`, nor `HOME` can resolve a base.
pub fn cdamux_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("CDAMUX_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(home));
    }
    let base = match std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".local/state"),
    };
    Some(base.join("cdamux"))
}

/// `$CDAMUX_HOME` when the process has it set (non-empty). Only an explicit home is
/// propagated into spawned panes: the XDG fallback is what #391 is leaving behind.
pub fn explicit_cdamux_home() -> Option<PathBuf> {
    std::env::var_os("CDAMUX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `$CDAMUX_HOME/<sub>` (sessions, agents, runs, …).
pub fn cdamux_state_dir(sub: &str) -> Option<PathBuf> {
    Some(cdamux_home()?.join(sub))
}

/// Create `dir` (and parents) 0700, and tighten `$CDAMUX_HOME` to 0700 when `dir` is under
/// it: briefs, inboxes and events carry message text other local users must not read (L4).
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    // Best effort, once: a home the user does not own must not break every state write.
    if let Some(home) = cdamux_home().filter(|h| dir.starts_with(h)) {
        if std::fs::metadata(&home).is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
            let _ = std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

/// `create(true)` options whose new file is 0600 (existing files keep their mode).
pub fn private_file_options() -> OpenOptions {
    let mut o = OpenOptions::new();
    o.create(true).mode(0o600);
    o
}

/// Serialise tests (unit + integration) that read or mutate process env (`CDAMUX_HOME`, `PATH`,
/// …). The variables of a surrounding orch session are gone while the guard lives (#969).
pub fn env_lock() -> EnvGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    EnvGuard { _hidden: HiddenSession::new(), _lock: lock }
}

/// Guard of [`env_lock`]. Field order matters: the variables are back before the lock is free.
#[must_use]
pub struct EnvGuard {
    _hidden: HiddenSession,
    _lock: std::sync::MutexGuard<'static, ()>,
}

/// Removes the session variables; drop puts them back and removes what the test left behind.
struct HiddenSession(Vec<(std::ffi::OsString, std::ffi::OsString)>);

impl HiddenSession {
    fn new() -> Self {
        let vars = session_vars();
        for (k, _) in &vars {
            std::env::remove_var(k);
        }
        Self(vars)
    }
}

impl Drop for HiddenSession {
    fn drop(&mut self) {
        for (k, _) in session_vars() {
            std::env::remove_var(k);
        }
        for (k, v) in self.0.drain(..) {
            std::env::set_var(k, v);
        }
    }
}

/// Test fixture (#675): holds [`env_lock`], points `CDAMUX_HOME` at a fresh dir under the OS
/// temp dir, and on drop deletes it and restores the previous value, so a test never leaks
/// into the live (or a sentinel) home. Public so integration tests and `cdamux-cli` share it.
pub struct TempHome {
    dir: PathBuf,
    prev: Option<std::ffi::OsString>,
    _guard: EnvGuard,
}

impl TempHome {
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let guard = env_lock();
        let dir = std::env::temp_dir().join(format!(
            "cdamux-test-home-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create temp CDAMUX_HOME");
        let prev = std::env::var_os("CDAMUX_HOME");
        std::env::set_var("CDAMUX_HOME", &dir);
        Self { dir, prev, _guard: guard }
    }

    /// Run `f` with the temp home active.
    pub fn with<F: FnOnce(&Path)>(f: F) {
        let home = Self::new();
        f(home.path());
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Default for TempHome {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var("CDAMUX_HOME", v),
            None => std::env::remove_var("CDAMUX_HOME"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_home_sets_then_restores_env_and_cleans_up() {
        let dir;
        {
            let h = TempHome::new();
            dir = h.path().to_path_buf();
            assert_eq!(cdamux_home().as_deref(), Some(dir.as_path()));
            assert!(dir.is_dir());
        }
        assert!(!dir.exists());
        assert_ne!(cdamux_home().as_deref(), Some(dir.as_path()));
    }

    #[test]
    fn env_lock_hides_the_session_variables_then_restores_them() {
        let _g = env_lock();
        assert_eq!(session_vars(), []);
        std::env::set_var("ORCH_TIER", "large");
        let hidden = HiddenSession::new();
        assert_eq!(session_vars(), []);
        std::env::set_var("ORCH_LEFT_BEHIND", "1");
        drop(hidden);
        assert_eq!(session_vars(), [("ORCH_TIER".into(), "large".into())]);
    }

    #[test]
    fn cdamux_home_prefers_env_then_xdg() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::env::set_var("CDAMUX_HOME", &home);
        assert_eq!(cdamux_home().as_deref(), Some(home.as_path()));
        assert_eq!(
            cdamux_state_dir("sessions").as_deref(),
            Some(home.join("sessions").as_path())
        );
        std::env::remove_var("CDAMUX_HOME");

        let xdg = dir.path().join("xdg");
        std::env::set_var("XDG_STATE_HOME", &xdg);
        assert_eq!(cdamux_home().unwrap(), xdg.join("cdamux"));
        std::env::remove_var("XDG_STATE_HOME");
    }

    #[test]
    fn private_dir_and_file_are_owner_only() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("CDAMUX_HOME", &home);
        create_private_dir(&home.join("inbox")).unwrap();
        let f = home.join("inbox/a.jsonl");
        private_file_options().append(true).open(&f).unwrap();
        std::env::remove_var("CDAMUX_HOME");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home), 0o700, "pre-existing home tightened");
        assert_eq!(mode(&home.join("inbox")), 0o700);
        assert_eq!(mode(&f), 0o600);
    }
}

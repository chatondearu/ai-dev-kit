//! Host-wide heavy verify slots (PLAN-679 slice 3, ADR-026 kept, ADR-031 §3): a port of
//! the former bash heavy lock. Same slot files, so one pool serves every holder:
//! `$CDAMUX_HOME/heavy/slot-<n>.<pid>/pid`.
//! A dead pid (or a zombie) frees its slot; the directory name carries the pid, so reaping
//! one holder never deletes a successor. Each transition also lands on the event log as
//! `lock{name: heavy, action: acquire|wait|release, path, holder}` (fail-open).

use crate::log::{emit, NewEvent};
use crate::paths::cdamux_home;
use serde_json::json;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(50);
const WAIT_PHASE: &str = "verify-wait";
const WAIT_MSG: &str = "waiting for heavy lock";

/// `orch_heavy_slots`: `ORCH_HEAVY_SLOTS`, default 1; zero, a leading zero or a
/// non-numeric value falls back to 1 (a 0-slot lock would wait forever).
pub fn slots() -> u32 {
    parse_slots(std::env::var("ORCH_HEAVY_SLOTS").ok().as_deref())
}

fn parse_slots(v: Option<&str>) -> u32 {
    match v {
        Some(s) if !s.is_empty() && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().unwrap_or(1)
        }
        _ => 1,
    }
}

/// `orch_heavy_dir`: `<cdamux home>/heavy`, shared across repos.
pub fn dir() -> Option<PathBuf> {
    Some(cdamux_home()?.join("heavy"))
}

/// 0-signal probe plus the zombie rule of `_orch_heavy_pid_live`.
fn pid_live(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the pid exists and may be signalled.
    if i32::try_from(pid).map_or(true, |p| unsafe { libc::kill(p, 0) } != 0) {
        return false;
    }
    let st = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    !st.starts_with('Z')
}

/// Pids of the `slot-<i>.*` directories, as `(path, pid)`; a name that is not a pid is
/// removed on the spot (`''|*[!0-9]*) rm -rf`).
fn holders(dir: &Path, i: u32) -> Vec<(PathBuf, u32)> {
    let prefix = format!("slot-{i}.");
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let path = e.path();
        let Some(rest) = e.file_name().to_str().and_then(|n| n.strip_prefix(&prefix).map(String::from)) else {
            continue;
        };
        if !path.is_dir() {
            continue;
        }
        match rest.parse::<u32>() {
            Ok(pid) if rest.bytes().all(|b| b.is_ascii_digit()) => out.push((path, pid)),
            _ => {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
    out
}

/// `_orch_heavy_try_slot`: `true` when `pid` owns slot `i`, `false` when another live pid
/// holds it. A dead holder is removed by its own directory name only.
fn try_slot(dir: &Path, i: u32, pid: u32) -> bool {
    let mine = dir.join(format!("slot-{i}.{pid}"));
    if mine.is_dir() {
        return true;
    }
    let mut busy = false;
    for (path, opid) in holders(dir, i) {
        if pid_live(opid) {
            busy = true;
        } else {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    if busy || std::fs::create_dir(&mine).is_err() {
        return false;
    }
    // Two waiters can both pass the scan; the one that sees a live peer drops.
    for (path, opid) in holders(dir, i) {
        if path == mine {
            continue;
        }
        if pid_live(opid) {
            let _ = std::fs::remove_dir_all(&mine);
            return false;
        }
        let _ = std::fs::remove_dir_all(path);
    }
    if std::fs::write(mine.join("pid"), format!("{pid}\n")).is_err() {
        let _ = std::fs::remove_dir_all(&mine);
        return false;
    }
    true
}

/// `<ORCH_REPO or .>/.orch/run/<worker id>.status`, the file the queue and heartbeats read.
fn status_file() -> Option<PathBuf> {
    let id: String = std::env::var("ORCH_WORKER_ID")
        .ok()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if id.is_empty() {
        return None;
    }
    let repo = std::env::var("ORCH_REPO").ok().filter(|r| !r.is_empty()).unwrap_or_else(|| ".".into());
    Some(Path::new(&repo).join(".orch/run").join(format!("{id}.status")))
}

/// `orch_heavy_clock_paused`: true while this worker is queued, so its silence clock freezes.
pub fn clock_paused() -> bool {
    status_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_some_and(|t| t.split('|').next() == Some(WAIT_PHASE))
}

fn lock_event(action: &str, path: &Path, holder: u32) {
    let mut ev = NewEvent::new("lock", json!({"name": "heavy", "action": action, "path": path.display().to_string(), "holder": holder}))
        .client("cdamux-verify");
    ev.run = std::env::var("ORCH_RUN_ID").ok().filter(|r| !r.is_empty());
    emit(ev);
}

/// A held slot; dropping it releases (a crash skips that and the next acquire reaps the pid).
#[derive(Debug)]
pub struct Hold {
    path: PathBuf,
    pid: u32,
}

impl Hold {
    pub fn slot_path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
        lock_event("release", &self.path, self.pid);
    }
}

/// `orch_heavy_acquire`: block until this process owns a slot. While queued it publishes
/// `phase=verify-wait` once (restored afterwards) and emits one `lock{wait}` event.
pub fn acquire() -> io::Result<Hold> {
    acquire_until(&|| false)
}

/// [`acquire`] that gives up with `Interrupted` once `stop` answers true.
pub fn acquire_until(stop: &dyn Fn() -> bool) -> io::Result<Hold> {
    let dir = dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no cdamux home"))?;
    std::fs::create_dir_all(&dir)?;
    let pid = std::process::id();
    let n = slots();
    let mut waiting: Option<Option<String>> = None;
    loop {
        if let Some(i) = (1..=n).find(|&i| try_slot(&dir, i, pid)) {
            if let Some(prev) = waiting {
                unmark_wait(prev);
            }
            let path = dir.join(format!("slot-{i}.{pid}"));
            lock_event("acquire", &path, pid);
            return Ok(Hold { path, pid });
        }
        if stop() {
            if let Some(prev) = waiting {
                unmark_wait(prev);
            }
            return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped while waiting"));
        }
        if waiting.is_none() {
            waiting = Some(mark_wait());
            lock_event("wait", &dir, pid);
        }
        // Pid-derived jitter: two waiters that dropped each other must not retry in lockstep.
        std::thread::sleep(POLL + Duration::from_millis(u64::from(pid % 8) * 7));
    }
}

/// Publish `verify-wait`; returns the status line it replaced.
fn mark_wait() -> Option<String> {
    let f = status_file()?;
    let prev = std::fs::read_to_string(&f).ok();
    let _ = crate::orch_dir::create(f.parent()?);
    let _ = std::fs::write(&f, format!("{WAIT_PHASE}|{WAIT_MSG}\n"));
    prev
}

/// Restore the phase from before the wait, if `verify-wait` is still the one showing.
fn unmark_wait(prev: Option<String>) {
    let Some(f) = status_file() else { return };
    if !clock_paused() {
        return;
    }
    match prev.filter(|p| !p.is_empty()) {
        Some(p) => {
            let _ = std::fs::write(&f, p);
        }
        None => {
            let _ = std::fs::remove_file(&f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    fn pidfile(dir: &Path, i: u32, pid: u32) {
        let d = dir.join(format!("slot-{i}.{pid}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("pid"), format!("{pid}\n")).unwrap();
    }

    fn dead_pid() -> u32 {
        let mut c = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = c.id();
        c.kill().unwrap();
        c.wait().unwrap();
        pid
    }

    #[test]
    fn slots_fallbacks() {
        assert_eq!(parse_slots(None), 1);
        assert_eq!(parse_slots(Some("4")), 4);
        for bad in ["0", "08", "foo", ""] {
            assert_eq!(parse_slots(Some(bad)), 1, "{bad}");
        }
    }

    #[test]
    fn dead_holder_reaped_live_successor_kept() {
        let t = tempfile::tempdir().unwrap();
        let dead = dead_pid();
        pidfile(t.path(), 1, dead);
        pidfile(t.path(), 1, std::process::id());
        assert!(!try_slot(t.path(), 1, 42_424_242), "a live holder keeps the slot");
        assert!(t.path().join(format!("slot-1.{}", std::process::id())).is_dir());
        assert!(!t.path().join(format!("slot-1.{dead}")).exists());
        assert!(!t.path().join("slot-1.42424242").exists());
        // Without the live one, the dead pid is reaped and the slot is taken.
        std::fs::remove_dir_all(t.path().join(format!("slot-1.{}", std::process::id()))).unwrap();
        pidfile(t.path(), 1, dead);
        assert!(try_slot(t.path(), 1, 42_424_242));
        assert!(!t.path().join(format!("slot-1.{dead}")).exists());
    }

    #[test]
    fn second_acquire_by_same_pid_reports_owned_slot() {
        let t = tempfile::tempdir().unwrap();
        assert!(try_slot(t.path(), 1, 7));
        assert!(try_slot(t.path(), 1, 7));
    }

    #[test]
    fn acquire_emits_events_and_marks_wait() {
        let home = crate::paths::TempHome::new();
        let repo = tempfile::tempdir().unwrap();
        std::env::set_var("ORCH_HEAVY_SLOTS", "1");
        std::env::set_var("ORCH_WORKER_ID", "722");
        std::env::set_var("ORCH_REPO", repo.path());
        let heavy = home.path().join("heavy");
        // A live holder (this test's parent shell pid is not safe: use a child).
        let mut holder = Command::new("sleep").arg("30").spawn().unwrap();
        pidfile(&heavy, 1, holder.id());
        let status = repo.path().join(".orch/run/722.status");
        let st = status.clone();
        let watcher = std::thread::spawn(move || {
            for _ in 0..100 {
                if std::fs::read_to_string(&st).is_ok_and(|t| t.starts_with("verify-wait|")) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        });
        let h = holder.id();
        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            // SAFETY: SIGKILL to the child spawned above.
            unsafe { libc::kill(h as i32, libc::SIGKILL) };
        });
        let hold = acquire().unwrap();
        assert!(watcher.join().unwrap(), "waiter published verify-wait");
        killer.join().unwrap();
        holder.wait().unwrap();
        assert!(!clock_paused(), "the phase is restored once the slot is taken");
        assert!(hold.slot_path().is_dir());
        drop(hold);
        let evs = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
        let actions: Vec<_> = evs
            .iter()
            .filter(|e| e["type"] == "lock" && e["data"]["name"] == "heavy")
            .map(|e| e["data"]["action"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(actions, ["wait", "acquire", "release"]);
        for k in ["ORCH_HEAVY_SLOTS", "ORCH_WORKER_ID", "ORCH_REPO"] {
            std::env::remove_var(k);
        }
    }
}

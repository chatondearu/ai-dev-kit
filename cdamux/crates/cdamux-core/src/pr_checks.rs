//! CI check state of a PR for Fleet: the `pr` events of the log (`pr watch`, `merge`) and
//! the state the link refresh cached; the newer one wins. Local files only, never `gh`.

use crate::links::LinkRef;
use crate::log;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    Green,
    Red,
    Pending,
}

impl CheckState {
    /// `state` of a `pr` `checks` event; `none` (no checks on the PR) draws nothing.
    fn from_event(s: &str) -> Option<Self> {
        match s {
            "green" => Some(Self::Green),
            "red" => Some(Self::Red),
            "pending" | "timeout" => Some(Self::Pending),
            _ => None,
        }
    }

    /// `statusCheckRollup` of `gh pr list`: check runs (`status`, `conclusion`) and
    /// commit statuses (`state`).
    pub(crate) fn from_rollup(rollup: &Value) -> Option<Self> {
        let items = rollup.as_array().filter(|a| !a.is_empty())?;
        let is = |i: &Value, k: &str, any: &[&str]| i[k].as_str().is_some_and(|v| any.contains(&v));
        const FAILED: &[&str] =
            &["FAILURE", "CANCELLED", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"];
        if items.iter().any(|i| is(i, "conclusion", FAILED) || is(i, "state", &["FAILURE", "ERROR"])) {
            return Some(Self::Red);
        }
        let pending = items.iter().any(|i| {
            is(i, "state", &["PENDING", "EXPECTED"])
                || (i["status"].is_string() && !is(i, "status", &["COMPLETED"]))
        });
        Some(if pending { Self::Pending } else { Self::Green })
    }
}

/// The main checkout of `dir` (a linked worktree maps to it), so an event written from one
/// checkout matches a session running in another. Reads `.git` only, never spawns git.
fn main_checkout(dir: &Path) -> PathBuf {
    for a in dir.ancestors() {
        let git = a.join(".git");
        if git.is_dir() {
            return a.to_path_buf();
        }
        if let Ok(s) = std::fs::read_to_string(&git) {
            let gitdir = s.strip_prefix("gitdir:").map(|g| PathBuf::from(g.trim()));
            return gitdir
                .and_then(|g| g.ancestors().find(|p| p.ends_with(".git")).and_then(Path::parent).map(Path::to_path_buf))
                .unwrap_or_else(|| a.to_path_buf());
        }
    }
    dir.to_path_buf()
}

/// Fold of the `pr` check events, keyed by repo and PR number.
#[derive(Debug, Default)]
pub struct PrChecks {
    /// `(ts in seconds, state)` of the last `checks` event.
    states: HashMap<(PathBuf, u64), (u64, Option<CheckState>)>,
    /// Where the live log was read up to: `(inode, bytes)`, and the last `seq` seen.
    at: Option<(u64, u64)>,
    cursor: u64,
    /// Checkout of each path seen, so the draw path walks the disk once per path.
    repos: RefCell<HashMap<PathBuf, PathBuf>>,
}

impl PrChecks {
    /// Read what the log in `dir` gained. Only the appended bytes of the live segment are
    /// read, except on the first call and after a seal. True when a state changed.
    pub fn refresh(&mut self, dir: &Path) -> bool {
        let live = dir.join("events.jsonl");
        let meta = std::fs::metadata(&live).ok().map(|m| (m.ino(), m.len()));
        let events = match (self.at, meta) {
            (Some((ino, from)), Some((now_ino, len))) if ino == now_ino && from <= len => {
                if from == len {
                    return false;
                }
                let mut buf = Vec::new();
                let read = std::fs::File::open(&live)
                    .and_then(|mut f| f.seek(SeekFrom::Start(from)).and_then(|_| f.read_to_end(&mut buf)));
                if read.is_err() {
                    return false;
                }
                // Stop at the last full line: the rest is read next time.
                let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
                self.at = Some((ino, from + end as u64));
                String::from_utf8_lossy(&buf[..end])
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .collect()
            }
            _ => {
                // Length taken before the read: a line appended meanwhile is read twice.
                self.at = meta;
                log::read_since(dir, self.cursor)
            }
        };
        let mut changed = false;
        for ev in &events {
            self.cursor = self.cursor.max(ev["seq"].as_u64().unwrap_or(0));
            let d = &ev["data"];
            if ev["type"] != "pr" || d["action"] != "checks" {
                continue;
            }
            let (Some(repo), Some(n), Some(state)) =
                (ev["repo"].as_str(), d["number"].as_u64(), d["state"].as_str())
            else {
                continue;
            };
            let key = (self.checkout(Path::new(repo)), n);
            let next = (ev["ts"].as_u64().unwrap_or(0) / 1000, CheckState::from_event(state));
            changed |= self.states.insert(key, next) != Some(next);
        }
        changed
    }

    fn checkout(&self, dir: &Path) -> PathBuf {
        self.repos.borrow_mut().entry(dir.to_path_buf()).or_insert_with(|| main_checkout(dir)).clone()
    }

    /// The mark of `pr`, seen from a checkout at `dir`: the newer of its cached state and
    /// the last event; `None` when neither knows.
    pub fn state(&self, dir: &Path, pr: &LinkRef) -> Option<CheckState> {
        if self.states.is_empty() {
            return pr.checks;
        }
        match (self.states.get(&(self.checkout(dir), u64::from(pr.number))), pr.checked_at) {
            (Some(&(ts, state)), cached) if cached.is_none_or(|c| ts >= c) => state,
            _ => pr.checks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{append_at, NewEvent};
    use serde_json::json;

    fn pr(checks: Option<CheckState>, checked_at: Option<u64>) -> LinkRef {
        LinkRef { number: 7, url: None, state: None, title: None, checks, checked_at }
    }

    #[test]
    fn newer_of_event_and_cache_wins_and_neither_draws_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, repo) = (tmp.path().join("log"), tmp.path().join("repo"));
        std::fs::create_dir_all(repo.join(".git/worktrees/w")).unwrap();
        let wt = tmp.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/w").display())).unwrap();
        let mut checks = PrChecks::default();
        checks.refresh(&dir);
        assert_eq!(checks.state(&wt, &pr(None, None)), None);

        let put = |ts: u64, state: &str| {
            let mut ev = NewEvent::new("pr", json!({"action": "checks", "number": 7, "state": state}));
            ev.repo = Some(repo.display().to_string());
            append_at(&dir, ev, ts * 1000, 8 << 20).unwrap();
        };
        put(100, "red");
        assert!(checks.refresh(&dir));
        // Seen from a worktree of the same repo.
        assert_eq!(checks.state(&wt, &pr(Some(CheckState::Green), Some(50))), Some(CheckState::Red));
        assert_eq!(checks.state(&wt, &pr(Some(CheckState::Green), Some(200))), Some(CheckState::Green));
        // Appended bytes only, on a later call.
        put(300, "green");
        assert!(checks.refresh(&dir));
        assert!(!checks.refresh(&dir));
        assert_eq!(checks.state(&repo, &pr(Some(CheckState::Red), Some(200))), Some(CheckState::Green));
        assert_eq!(checks.state(tmp.path(), &pr(None, None)), None, "other repo");
    }

    #[test]
    fn rollup_states() {
        let s = |v| CheckState::from_rollup(&v);
        assert_eq!(s(json!([])), None);
        assert_eq!(s(json!([{"status": "COMPLETED", "conclusion": "SUCCESS"}, {"state": "SUCCESS"}])), Some(CheckState::Green));
        assert_eq!(s(json!([{"status": "IN_PROGRESS", "conclusion": ""}])), Some(CheckState::Pending));
        assert_eq!(s(json!([{"status": "QUEUED"}, {"state": "ERROR"}])), Some(CheckState::Red));
    }
}

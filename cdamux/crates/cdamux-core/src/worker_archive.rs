//! Per-agent archive reads and safe worktree removal (#660, neomind#487 Fermer/Archiver).
//!
//! `worker kill --archive` reuses [`crate::archive_agent`]: the record moves to
//! `$CDAMUX_HOME/archive/agents/` and its events stay in the journal. This module lists
//! those records and removes an agent's worktree, but only when nothing can be lost.

use crate::collect::canonical_lossy;
use crate::paths::cdamux_home;
use crate::state::{state_get, StateKind};
use crate::worktree_clean::{branch_name, git_out, is_linked_worktree};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Agent records moved to `archive/agents/` (by `kill --archive`, dismiss or `state gc`), by id.
pub fn archived_agents() -> Vec<(String, Value)> {
    let Some(dir) = cdamux_home().map(|h| h.join("archive").join("agents")) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Value)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let v: Value = serde_json::from_str(&fs::read_to_string(&p).ok()?).ok()?;
            let id = v.get("id").and_then(Value::as_str).map(str::to_string)?;
            Some((id, v))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The live record of `id`, else its archived one.
pub fn agent_record_any(id: &str) -> Option<Value> {
    state_get(StateKind::Agents, id)
        .ok()
        .flatten()
        .or_else(|| archived_agents().into_iter().find(|(i, _)| i == id).map(|(_, v)| v))
}

/// What [`remove_worktree`] removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedWorktree {
    pub worktree: PathBuf,
    /// Branch left in place (`None`: detached).
    pub branch: Option<String>,
}

/// Git on a worktree a worker wrote: no fsmonitor program runs for it, and no cache may
/// hide a file.
const UNTRUSTED: [&str; 4] = ["-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false"];

/// What removing the worktree `top` would lose: uncommitted or untracked changes (also those
/// git was told to overlook), or commits no remote has.
pub(crate) fn unsaved_work(top: &Path) -> Result<(), String> {
    let git = |args: &[&str]| git_out(top, &[UNTRUSTED.as_slice(), args].concat());
    let locked = git(&["rev-parse", "--path-format=absolute", "--git-path", "locked"])
        .ok_or("cannot read the git dir")?;
    if Path::new(locked.trim()).exists() {
        return Err("the worktree is locked".into());
    }
    // Before any `status`: git would enter a submodule and run the filters its own config
    // names, and a worker writes that config. A gitlink is mode 160000.
    let index = git(&["ls-files", "-s"]).ok_or("cannot read the index")?;
    if index.lines().any(|l| l.starts_with("160000 ")) {
        return Err("the worktree holds a submodule or nested repository".into());
    }
    let status = git(&["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=all"])
        .ok_or("cannot read git status")?;
    if !status.trim().is_empty() {
        return Err("uncommitted changes in the worktree".into());
    }
    // `ls-files -v`: lowercase = assume-unchanged, `S` = skip-worktree; status skips both.
    let files = git(&["ls-files", "-v"]).ok_or("cannot list tracked files")?;
    if files.lines().any(|l| l.starts_with(|c: char| c == 'S' || c.is_ascii_lowercase())) {
        return Err("files marked assume-unchanged or skip-worktree".into());
    }
    // Commits reachable from HEAD but from no remote-tracking ref: lost if the worktree goes.
    let ahead = git(&["rev-list", "--count", "HEAD", "--not", "--remotes"])
        .and_then(|s| s.trim().parse::<u64>().ok())
        .ok_or("cannot count unpushed commits")?;
    if ahead > 0 {
        return Err(format!("{ahead} unpushed commit(s)"));
    }
    Ok(())
}

/// Remove the linked worktree holding `dir` with a plain `git worktree remove` (never
/// `--force`, never the branch). Refuses, with one reason, when `dir` is not a linked
/// worktree, a tmux session runs inside it (`sessions` `None`: tmux unreadable), it has
/// uncommitted or untracked changes, or `HEAD` holds commits no remote has.
pub fn remove_worktree(
    dir: &Path,
    sessions: Option<&[(String, PathBuf)]>,
) -> Result<RemovedWorktree, String> {
    if !dir.is_dir() {
        return Err(format!("{} does not exist", dir.display()));
    }
    let top = git_out(dir, &["rev-parse", "--show-toplevel"])
        .map(|s| PathBuf::from(s.trim()))
        .ok_or_else(|| format!("{} is not a git checkout", dir.display()))?;
    if !is_linked_worktree(&top) {
        return Err(format!("{} is not a linked worktree", top.display()));
    }
    let sessions = sessions.ok_or("cannot list tmux sessions")?;
    let canon = top.canonicalize().unwrap_or_else(|_| top.clone());
    if let Some((name, _)) = sessions
        .iter()
        .find(|(_, p)| p.starts_with(&top) || canonical_lossy(p).starts_with(&canon))
    {
        return Err(format!("tmux session '{name}' still runs in the worktree"));
    }
    unsaved_work(&top)?;
    let common = git_out(&top, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .map(|s| PathBuf::from(s.trim()))
        .ok_or("cannot find the main repository")?;
    let branch = branch_name(&top);
    let out = Command::new("git")
        .arg("--git-dir")
        .arg(&common)
        .args(UNTRUSTED)
        .args(["worktree", "remove"])
        .arg(&top)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git worktree remove: {}", err.lines().next().unwrap_or("failed")));
    }
    Ok(RemovedWorktree { worktree: top, branch })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// `<tmp>/main` cloned from a bare `<tmp>/origin`, plus worktree `<tmp>/wt` on `feat`.
    fn fixture(tmp: &Path) -> (PathBuf, PathBuf) {
        // macOS tempdirs sit behind a symlink (/var -> /private/var); git reports the real path.
        let tmp = &tmp.canonicalize().unwrap();
        let (origin, main, wt) = (tmp.join("origin"), tmp.join("main"), tmp.join("wt"));
        git(tmp, &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        git(tmp, &["clone", "-q", origin.to_str().unwrap(), main.to_str().unwrap()]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["push", "-q", "origin", "HEAD:main"]);
        git(&main, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
        (main, wt)
    }

    #[test]
    fn refuses_each_unsafe_case_then_removes_and_keeps_the_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let (main, wt) = fixture(tmp.path());
        let none: &[(String, PathBuf)] = &[];
        let reason = |r: Result<RemovedWorktree, String>| r.unwrap_err();

        assert!(reason(remove_worktree(&main, Some(none))).contains("not a linked worktree"));
        assert!(reason(remove_worktree(&tmp.path().join("nope"), Some(none))).contains("does not exist"));
        assert!(reason(remove_worktree(&wt, None)).contains("tmux"));
        let live = vec![("s".to_string(), wt.join("sub"))];
        assert!(reason(remove_worktree(&wt, Some(&live))).contains("tmux session 's'"));

        fs::write(wt.join("new.txt"), "x").unwrap();
        assert!(reason(remove_worktree(&wt, Some(none))).contains("uncommitted"), "untracked");
        git(&wt, &["add", "new.txt"]);
        assert!(reason(remove_worktree(&wt, Some(none))).contains("uncommitted"), "staged");
        git(&wt, &["commit", "-q", "-m", "work"]);
        assert!(reason(remove_worktree(&wt, Some(none))).contains("1 unpushed"));
        assert!(wt.is_dir());

        git(&wt, &["push", "-q", "origin", "feat"]);
        let done = remove_worktree(&wt, Some(none)).unwrap();
        assert_eq!(done.branch.as_deref(), Some("feat"));
        assert!(!wt.exists());
        git(&main, &["rev-parse", "--verify", "-q", "feat"]);
    }

    #[test]
    fn no_tmux_server_counts_as_no_session() {
        assert!(crate::tmux::is_no_server_error("no server running on /tmp/tmux-1000/default"));
        assert!(crate::tmux::is_no_server_error(
            "error connecting to /tmp/tmux-1000/default (No such file or directory)"
        ));
        assert!(!crate::tmux::is_no_server_error("protocol version mismatch"));
    }

    #[test]
    fn fresh_worktree_without_commits_is_removable() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, wt) = fixture(tmp.path());
        assert!(remove_worktree(&wt, Some(&[])).is_ok());
        assert!(!wt.exists());
    }
}

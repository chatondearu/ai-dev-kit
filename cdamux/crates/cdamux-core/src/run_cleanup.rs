//! `cdamux run cleanup` (PLAN-905, ADR-033 decision 8): port of `orch-cleanup.sh`. Removes leftover
//! worktrees under `<repo>/.orch/worktrees`, dry-run unless `apply`. Nothing outside that
//! directory is touched; an entry that is no git worktree is skipped.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Lines for stdout, in order.
    pub lines: Vec<String>,
    /// Lines for stderr.
    pub warnings: Vec<String>,
    pub removed: usize,
    pub skipped: usize,
}

/// `names`: only these entries of `.orch/worktrees` (empty: all). A name with a path
/// separator or `..` is skipped, so the cleanup cannot leave the directory.
pub fn run(repo: &Path, names: &[String], apply: bool) -> Report {
    let mut rep = Report::default();
    let root = repo.join(".orch/worktrees");
    if !root.is_dir() {
        rep.lines.push(format!("orch-cleanup: no {}", root.display()));
        return rep;
    }
    let paths: Vec<PathBuf> = if names.is_empty() {
        let mut all: Vec<PathBuf> = std::fs::read_dir(&root).map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect()).unwrap_or_default();
        all.sort();
        all
    } else {
        names.iter().filter(|n| !n.is_empty() && !n.contains('/') && *n != "." && *n != "..").map(|n| root.join(n)).collect()
    };
    for path in paths.iter().filter(|p| p.is_dir()) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !path.join(".git").exists() {
            rep.lines.push(format!("skip (not a git worktree): {name}"));
            rep.skipped += 1;
        } else if !apply {
            rep.lines.push(format!("dry-run: would remove {}", path.display()));
            rep.removed += 1;
        } else if remove_worktree(repo, path) {
            rep.lines.push(format!("removed {}", path.display()));
            rep.removed += 1;
        } else {
            rep.warnings.push(format!("warn: git worktree remove failed for {}; leaving in place", path.display()));
            rep.skipped += 1;
        }
    }
    rep.lines.push(format!("orch-cleanup: candidates={} skipped={} apply={} dry-run={}", rep.removed, rep.skipped, u8::from(apply), u8::from(!apply)));
    rep
}

fn remove_worktree(repo: &Path, path: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["worktree", "remove", "--force"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;

    fn git(dir: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success());
    }

    fn lab() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().canonicalize().unwrap();
        for a in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"], &["commit", "-q", "--allow-empty", "-m", "init"]] {
            git(&repo, a);
        }
        std::fs::create_dir_all(repo.join(".orch/worktrees/plain")).unwrap();
        git(&repo, &["worktree", "add", "-q", "-b", "feat/t", repo.join(".orch/worktrees/1-issue-1").to_str().unwrap()]);
        (dir, repo)
    }

    #[test]
    fn dry_run_keeps_everything_and_skips_plain_dirs() {
        let (_d, repo) = lab();
        let rep = run(&repo, &[], false);
        assert!(repo.join(".orch/worktrees/1-issue-1").exists());
        assert_eq!((rep.removed, rep.skipped), (1, 1));
        assert!(rep.lines.iter().any(|l| l.starts_with("dry-run: would remove ")));
        assert!(rep.lines.contains(&"skip (not a git worktree): plain".to_string()));
    }

    #[test]
    fn apply_removes_the_worktree_but_not_plain_dirs_or_escapes() {
        let (_d, repo) = lab();
        let rep = run(&repo, &["../..".into(), "1-issue-1".into(), "plain".into()], true);
        assert!(!repo.join(".orch/worktrees/1-issue-1").exists());
        assert!(repo.join(".orch/worktrees/plain").exists());
        assert_eq!((rep.removed, rep.skipped), (1, 1));
    }
}

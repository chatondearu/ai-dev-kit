//! `worker spawn --from-wip`: hand the uncommitted work of a checkout to a worker as a
//! patch the worker applies in its own worktree. The checkout is only read: every git
//! command that writes an index works on a throwaway one (`GIT_INDEX_FILE`).

use crate::paths::{cdamux_state_dir, create_private_dir};
use crate::state::{generate_run_id, write_atomic};
use crate::worker::shell_single_quote;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The uncommitted work of a checkout, checked to apply on the worker's base.
#[derive(Debug)]
pub(crate) struct WipSnapshot {
    patch: Vec<u8>,
    files: usize,
    checkout: PathBuf,
}

/// A written patch: what the worker applies and how the maintainer cleans the checkout.
#[derive(Debug, Clone)]
pub struct WipHandoff {
    pub patch: PathBuf,
    pub files: usize,
    pub checkout: PathBuf,
}

impl WipHandoff {
    /// First instruction of the worker prompt.
    pub(crate) fn instruction(&self) -> String {
        format!(
            "First step, before anything else: run `git apply {}` in your worktree. It holds the \
             uncommitted work of {} that you continue. If it fails, report an error and stop.",
            shell_single_quote(&self.patch.to_string_lossy()),
            self.checkout.display()
        )
    }

    /// One line for the maintainer. A stash, so nothing is lost; `git -C`, so it cannot
    /// hit another checkout.
    pub fn cleanup_line(&self, worker: &str) -> String {
        format!(
            "git -C {} stash push -u -m cdamux-wip-{worker}",
            shell_single_quote(&self.checkout.to_string_lossy())
        )
    }
}

/// Run git in `repo` on the index at `index`.
fn git(repo: &Path, index: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_INDEX_FILE", index)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("git {}: {}", args[0], err.trim().replace('\n', "; ")))
    }
}

/// Tracked changes and untracked files of `checkout` against its `HEAD` (ignored files
/// stay out), refused when there are none or when they do not apply on `base`.
pub(crate) fn snapshot(checkout: &Path, base: &str) -> Result<WipSnapshot, String> {
    let id = generate_run_id().ok_or("urandom unavailable")?;
    let tmp = cdamux_state_dir("wip").ok_or("no CDAMUX_HOME")?.join(format!("tmp-{id}"));
    create_private_dir(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    let out = snapshot_in(&tmp, checkout, base);
    let _ = std::fs::remove_dir_all(&tmp);
    out
}

fn snapshot_in(tmp: &Path, checkout: &Path, base: &str) -> Result<WipSnapshot, String> {
    let index = tmp.join("index");
    // Start from a copy of the real index: it knows files force-added despite .gitignore.
    let real = git(checkout, &index, &["rev-parse", "--git-dir"])?;
    let real = checkout.join(String::from_utf8_lossy(&real).trim()).join("index");
    if real.is_file() {
        copy_keeping_mtime(&real, &index).map_err(|e| format!("copy the git index: {e}"))?;
    } else {
        git(checkout, &index, &["read-tree", "HEAD"])?;
    }
    git(checkout, &index, &["add", "-A"])?;

    // `:<old mode> <new mode> <old> <new> <status>\0<path>\0` per file.
    let raw = git(checkout, &index, &["diff-index", "--cached", "--raw", "-z", "HEAD"])?;
    let mut fields = raw.split(|&b| b == 0).filter(|f| !f.is_empty());
    let mut files = 0;
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        if String::from_utf8_lossy(meta).split(' ').take(2).any(|m| m.ends_with("160000")) {
            return Err(format!(
                "--from-wip cannot carry the nested repository or submodule '{}'",
                String::from_utf8_lossy(path)
            ));
        }
        files += 1;
    }
    if files == 0 {
        return Err(format!("--from-wip: {} has no uncommitted change", checkout.display()));
    }
    // Plumbing diff with explicit prefixes: user diff config cannot change the format.
    let patch = git(
        checkout,
        &index,
        &["diff-index", "--cached", "-p", "--binary", "--no-ext-diff", "--no-textconv",
          "--src-prefix=a/", "--dst-prefix=b/", "HEAD"],
    )?;

    let patch_file = tmp.join("wip.patch");
    write_atomic(&patch_file, &patch).map_err(|e| format!("write patch: {e}"))?;
    let on_base = tmp.join("base-index");
    git(checkout, &on_base, &["read-tree", base])?;
    git(checkout, &on_base, &["apply", "--cached", "--check", &patch_file.to_string_lossy()]).map_err(|e| {
        format!("--from-wip: the uncommitted work of {} does not apply on {base}: {e}", checkout.display())
    })?;
    Ok(WipSnapshot { patch, files, checkout: checkout.to_path_buf() })
}

/// Git rechecks files as new as the index file itself ("racy git"): a copy with a newer
/// mtime would hide a change made in the same instant as the last index write.
fn copy_keeping_mtime(from: &Path, to: &Path) -> std::io::Result<()> {
    let modified = std::fs::metadata(from)?.modified()?;
    std::fs::copy(from, to)?;
    std::fs::File::options().write(true).open(to)?.set_modified(modified)
}

impl WipSnapshot {
    /// Write the patch 0600 under `$CDAMUX_HOME/wip/`. The name holds no worker name:
    /// the worker types this path, and its guard reads words such as "push" in it.
    pub(crate) fn write(self, run: &str) -> Result<WipHandoff, String> {
        let id = generate_run_id().ok_or("urandom unavailable")?;
        let patch = cdamux_state_dir("wip").ok_or("no CDAMUX_HOME")?.join(format!("{run}-{id}.patch"));
        write_atomic(&patch, &self.patch).map_err(|e| format!("write {}: {e}", patch.display()))?;
        Ok(WipHandoff { patch, files: self.files, checkout: self.checkout })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::paths::env_lock;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn run(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn snapshot_reproduces_the_work_and_leaves_the_checkout_alone() {
        let _g = env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", tmp.path().join("home"));
        let repo = tmp.path().join("my repo");
        fs::create_dir(&repo).unwrap();
        run(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join(".gitignore"), "*.secret\n").unwrap();
        fs::write(repo.join("modified"), "one\n").unwrap();
        fs::write(repo.join("deleted"), "bye\n").unwrap();
        fs::write(repo.join("binary"), [0u8, 1, 2]).unwrap();
        run(&repo, &["add", "-A"]);
        run(&repo, &["commit", "-q", "-m", "init"]);

        let clean = snapshot(&repo, "HEAD").unwrap_err();
        assert!(clean.contains("no uncommitted change"), "{clean}");

        fs::write(repo.join("modified"), "two\n").unwrap();
        fs::remove_file(repo.join("deleted")).unwrap();
        fs::write(repo.join("binary"), [0u8, 9, 9, 0]).unwrap();
        fs::write(repo.join("untracked"), "new\n").unwrap();
        fs::write(repo.join("key.secret"), "no\n").unwrap();
        fs::write(repo.join("forced.secret"), "yes\n").unwrap();
        run(&repo, &["add", "-f", "forced.secret"]);
        let status = run(&repo, &["status", "--porcelain"]);
        let index = fs::read(repo.join(".git/index")).unwrap();

        let handoff = snapshot(&repo, "HEAD").unwrap().write("r-test1").unwrap();
        assert_eq!(handoff.files, 5);
        assert_eq!(fs::metadata(&handoff.patch).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index, "index untouched");
        assert_eq!(run(&repo, &["status", "--porcelain"]), status);

        let wt = tmp.path().join("wt");
        run(&repo, &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap(), "HEAD"]);
        run(&wt, &["apply", handoff.patch.to_str().unwrap()]);
        assert_eq!(fs::read_to_string(wt.join("modified")).unwrap(), "two\n");
        assert!(!wt.join("deleted").exists());
        assert_eq!(fs::read(wt.join("binary")).unwrap(), [0u8, 9, 9, 0]);
        assert_eq!(fs::read_to_string(wt.join("untracked")).unwrap(), "new\n");
        assert_eq!(fs::read_to_string(wt.join("forced.secret")).unwrap(), "yes\n");
        assert!(!wt.join("key.secret").exists(), "ignored file stays out");

        assert_eq!(
            handoff.cleanup_line("api"),
            format!("git -C '{}' stash push -u -m cdamux-wip-api", repo.display())
        );

        // A base that changed the same line: refused.
        run(&wt, &["checkout", "-q", "--", "."]);
        run(&wt, &["clean", "-qfdx"]);
        fs::write(wt.join("modified"), "other\n").unwrap();
        run(&wt, &["commit", "-q", "-am", "diverge"]);
        let conflict = snapshot(&repo, "w").unwrap_err();
        assert!(conflict.contains("does not apply on w"), "{conflict}");

        // A nested repository would be silently dropped by a patch: refused.
        let nested = repo.join("nested");
        fs::create_dir(&nested).unwrap();
        run(&nested, &["init", "-q"]);
        run(&nested, &["commit", "-q", "--allow-empty", "-m", "n"]);
        let refused = snapshot(&repo, "HEAD").unwrap_err();
        assert!(refused.contains("nested"), "{refused}");
        std::env::remove_var("CDAMUX_HOME");
    }
}

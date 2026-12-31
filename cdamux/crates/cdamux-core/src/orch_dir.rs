//! `.orch/`, the run files cdamux leaves in a repo. Whatever creates it goes through here, so
//! git ignores it without the project having to list it in `.gitignore`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const PATTERN: &str = ".orch/";

/// `create_dir_all(dir)` for `.orch` or a folder under it; the repo then excludes `.orch/`.
pub fn create(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    if let Some(orch) = dir.ancestors().find(|a| a.file_name().is_some_and(|n| n == ".orch")) {
        if let Some(root) = orch.parent() {
            exclude(root);
        }
    }
    Ok(())
}

/// The `info/exclude` of the repo holding `root` (shared by its worktrees).
fn exclude_file(root: &Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-path", "info/exclude"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
    (out.status.success() && !path.is_empty()).then(|| root.join(path))
}

/// Add `.orch/` to the exclude file once. Best effort: no git, or a read-only git dir (a
/// sandbox), leaves it as it is.
fn exclude(root: &Path) {
    let Some(file) = exclude_file(root) else { return };
    let old = match fs::read(&file) {
        Ok(old) => old,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return,
    };
    if old.split(|b| *b == b'\n').any(|l| l.strip_suffix(b"\r").unwrap_or(l) == PATTERN.as_bytes()) {
        return;
    }
    let sep = if old.is_empty() || old.ends_with(b"\n") { "" } else { "\n" };
    if let Some(info) = file.parent() {
        let _ = fs::create_dir_all(info);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{sep}{PATTERN}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = crate::hermetic::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn creating_it_excludes_it_once_in_the_repo_and_its_worktrees() {
        let t = tempfile::tempdir().unwrap();
        let (main, wt) = (t.path().join("main"), t.path().join("wt"));
        fs::create_dir(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap()]);
        let file = main.join(".git/info/exclude");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "kept").unwrap();
        // From a linked worktree: the shared exclude file, the line before it left whole.
        create(&wt.join(".orch/run")).unwrap();
        create(&main.join(".orch")).unwrap();
        create(&wt.join(".orch/run")).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "kept\n.orch/\n");
        for dir in [&main, &wt] {
            fs::write(dir.join(".orch/x"), "x").unwrap();
            assert_eq!(git(dir, &["status", "--porcelain"]), "", "{}", dir.display());
        }
    }

    #[test]
    fn outside_git_and_outside_orch_only_the_folder_is_made() {
        let t = tempfile::tempdir().unwrap();
        create(&t.path().join(".orch/queue")).unwrap();
        create(&t.path().join("plain")).unwrap();
        assert!(t.path().join(".orch/queue").is_dir() && t.path().join("plain").is_dir());
        assert!(!t.path().join(".git").exists());
    }
}

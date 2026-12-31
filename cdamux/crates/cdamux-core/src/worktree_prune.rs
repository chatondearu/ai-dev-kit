//! `git worktree prune`, on the host only. A sandbox binds part of the disk: a worktree it
//! cannot see looks deleted there, and pruning would drop the record of live work.

use std::path::Path;
use std::process::Command;

/// The sandbox this process runs in, if one says so: the cdamux one (any client), or Codex's
/// own.
pub fn sandbox() -> Option<&'static str> {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    if set("CDAMUX_BROKER") {
        Some("the cdamux sandbox")
    } else if set("CODEX_SANDBOX") || set("CODEX_SANDBOX_NETWORK_DISABLED") {
        Some("the Codex sandbox")
    } else {
        None
    }
}

/// Drop the records of worktrees whose folder is gone and return what git reported, one line
/// per record; `dry_run` only reports. Refused in a [`sandbox`].
pub fn prune_worktrees(repo: &Path, dry_run: bool) -> Result<String, String> {
    if let Some(why) = sandbox() {
        return Err(format!(
            "worktree records are not pruned inside {why}: live worktrees it cannot see look deleted; run it on the host"
        ));
    }
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(["worktree", "prune", "--verbose"]);
    if dry_run {
        cmd.arg("--dry-run");
    }
    let out = cmd.output().map_err(|e| format!("git: {e}"))?;
    // git reports the records on stderr.
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(said)
    } else {
        Err(said)
    }
}

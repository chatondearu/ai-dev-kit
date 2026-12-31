//! `cdamux worktree prune`: `git worktree prune`, on the host only.

use std::path::PathBuf;
use std::process::ExitCode;

pub fn run(path: Option<String>, dry_run: bool) -> ExitCode {
    // A worker or run agent sees a partial disk, under its own client's sandbox too.
    if !cdamux_core::model_guard::caller_is_human_or_orchestrator() {
        eprintln!("worktree prune: run by a worker or agent; it runs on the host only, from a shell or an orchestrator");
        return ExitCode::from(1);
    }
    let repo = path.map_or_else(|| PathBuf::from("."), PathBuf::from);
    match cdamux_core::prune_worktrees(&repo, dry_run) {
        Ok(said) => {
            if !said.is_empty() {
                println!("{said}");
            }
            let n = said.lines().count();
            println!("worktree prune: {} {n} record(s)", if dry_run { "would drop" } else { "dropped" });
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("worktree prune: {e}");
            ExitCode::from(1)
        }
    }
}

//! `cdamux worktree prune`: records of deleted worktrees go on the host, never from a sandbox
//! or a worker.

use cdamux_core::hermetic::Command;
use std::fs;
use std::path::Path;
use std::process::Output;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn records_are_pruned_on_the_host_only() {
    let t = tempfile::tempdir().unwrap();
    let (main, wt) = (t.path().join("main"), t.path().join("gone"));
    fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&main, &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap()]);
    fs::remove_dir_all(&wt).unwrap();
    let record = main.join(".git/worktrees/gone");

    let run = |dry: bool, env: Option<(&str, &str)>| -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cdamux"));
        cmd.args(["worktree", "prune", "--path"]).arg(&main).env("CDAMUX_HOME", t.path().join("cdh"));
        // Set by a Codex session this test may run in.
        cmd.env_remove("CODEX_SANDBOX").env_remove("CODEX_SANDBOX_NETWORK_DISABLED");
        if dry {
            cmd.arg("--dry-run");
        }
        if let Some((k, v)) = env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    };
    for env in [
        ("CDAMUX_BROKER", "/run/b.sock"),
        ("CDAMUX_AGENT_ID", "a-unknown"),
        ("CDAMUX_AGENT_RUN", "1"),
        ("CODEX_SANDBOX", "seatbelt"),
        ("CODEX_SANDBOX_NETWORK_DISABLED", "1"),
    ] {
        let out = run(false, Some(env));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains("on the host"), "{env:?}: {err}");
        assert!(record.is_dir(), "{env:?}");
    }
    let dry = run(true, None);
    assert!(dry.status.success() && String::from_utf8_lossy(&dry.stdout).contains("would drop 1 record(s)"), "{dry:?}");
    assert!(record.is_dir());
    let real = run(false, None);
    assert!(real.status.success() && String::from_utf8_lossy(&real.stdout).contains("dropped 1 record(s)"), "{real:?}");
    assert!(!record.exists());
}

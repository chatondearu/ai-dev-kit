//! `cdamux run --issue` flag parity with the bash harness (PLAN-906): repeated `--issue`, `--fail-fast`,
//! `--graph-plan`, `--sandbox`. A stub agent that fails keeps every case hermetic and fast.

use cdamux_core::hermetic::Command;
use std::path::Path;
use std::process::Output;

fn repo() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    for a in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"], &["commit", "-q", "--allow-empty", "-m", "init"]] {
        assert!(Command::new("git").arg("-C").arg(&repo).args(a).status().unwrap().success());
    }
    (dir, repo)
}

fn run(home: &Path, repo: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cdamux"));
    c.env("CDAMUX_HOME", home).env("ORCH_FRONTIER", "0").env("ORCH_QUEUE_POLL_SECS", "0.05").env_remove("ORCH_AGENT").env_remove("CDAMUX_AGENT_ID");
    c.args(["run", "--repo"]).arg(repo).args(args).output().unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn sandbox_is_refused_with_exit_2() {
    let (d, repo) = repo();
    let out = run(d.path(), &repo, &["--issue", "1", "--agent", "exit 1", "--sandbox"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("--sandbox is not supported"));
}

#[test]
fn graph_plan_needs_one_issue_and_a_file() {
    let (d, repo) = repo();
    let plan = repo.join("plan.json");
    std::fs::write(&plan, r#"{"issue": 1, "tasks": [{"id": "a", "prompt": "x", "paths": ["src/"]}]}"#).unwrap();
    let p = plan.to_str().unwrap();
    let out = run(d.path(), &repo, &["--issue", "1", "--issue", "2", "--agent", "exit 1", "--graph-plan", p]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("graph-plan requires exactly one --issue"));

    let out = run(d.path(), &repo, &["--issue", "1", "--agent", "exit 1", "--graph-plan", "/nonexistent/plan.json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("graph-plan: missing file"));

    let out = run(d.path(), &repo, &["--issue", "1", "--agent", "exit 1", "--graph-plan", p, "--dry-run"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with(&format!("graph-plan issue=1 file={p}\n")));
}

#[test]
fn repeated_issue_runs_each_and_summarises() {
    let (d, repo) = repo();
    let out = run(d.path(), &repo, &["--issue", "11", "--issue", "12", "--agent", "exit 1"]);
    let so = text(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{so}{}", text(&out.stderr));
    assert!(so.contains("summary #11 blocked") && so.contains("summary #12 blocked"), "{so}");
}

#[test]
fn fail_fast_starts_no_issue_after_the_first_failure() {
    let (d, repo) = repo();
    let out = run(d.path(), &repo, &["--issue", "11", "--issue", "12", "--agent", "exit 1", "--fail-fast"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(!text(&out.stdout).contains("summary"));
    assert!(!text(&out.stderr).contains("#12"), "{}", text(&out.stderr));
}

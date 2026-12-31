//! Binary test of `cdamux measures` with a fake `gh` and a real git history: merged PRs,
//! the card delay, recorded facts, `unknown` when nothing was measured, no write.

use cdamux_core::hermetic::{write_exe, Command};
use serde_json::Value;
use std::path::Path;

fn git(repo: &Path, date: &str, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn commit(repo: &Path, date: &str, status: &str) {
    std::fs::write(repo.join("foam/board/card.md"), format!("---\nstatus: {status}\n---\n")).unwrap();
    git(repo, date, &["add", "."]);
    git(repo, date, &["commit", "-qm", status]);
}

#[test]
fn measures_read_gh_git_and_the_log_and_write_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, repo, bin) = (tmp.path().join("home"), tmp.path().join("repo"), tmp.path().join("bin"));
    std::fs::create_dir_all(repo.join("foam/board")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    git(&repo, "2026-01-05T00:00:00Z", &["init", "-q"]);
    commit(&repo, "2026-01-05T00:00:00Z", "ready");
    commit(&repo, "2026-01-07T00:00:00Z", "in-review");
    write_exe(
        &bin.join("gh"),
        r#"#!/bin/sh
echo '[{"number":4,"mergedAt":"2026-01-07T00:00:00Z","additions":8,"deletions":2,"changedFiles":2,"files":[{"path":"foam/board/card.md"},{"path":"src/a.rs"}]}]'
"#,
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .current_dir(&repo)
            .env("CDAMUX_HOME", &home)
            .env("PATH", &path)
            .output()
            .expect("spawn cdamux")
    };

    let out = run(&["measures", "--since", "2026-01-07", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["since"], "2026-01-05");
    let week = &report["rows"][0];
    assert_eq!(week["merged_prs"], 1);
    assert_eq!(week["ready_to_merged_s"]["median"], 2 * 86_400);
    assert_eq!(week["diff_lines"]["median"], 10);
    for unmeasured in ["interventions_per_pr", "cost_per_pr", "review_rounds_per_pr", "findings_accepted", "findings_rejected"] {
        assert!(week[unmeasured].is_null(), "{unmeasured}: {week}");
    }
    assert!(!home.exists(), "read-only");

    // gh cannot answer: the count is unknown, not zero.
    write_exe(&bin.join("gh"), "#!/bin/sh\necho 'not logged in' >&2\nexit 1\n");
    let text = String::from_utf8(run(&["measures", "--since", "2026-01-05"]).stdout).unwrap();
    assert!(text.contains("| 2026-01-05 | unknown |"), "{text}");
    assert!(text.contains("Merged PRs unknown:") && text.contains("not logged in"), "{text}");

    assert_eq!(run(&["measures", "--since", "last week"]).status.code(), Some(2));
}

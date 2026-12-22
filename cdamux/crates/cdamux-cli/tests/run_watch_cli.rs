//! `cdamux run --watch` end to end with a stub `gh` and a stub board: the exit code without an
//! agent, and `--once --dry-run` listing the eligible ids without claiming or spawning.

use cdamux_core::hermetic::Command;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const GH: &str = r#"#!/usr/bin/env bash
[ -n "$GH_FAIL" ] && case "$*" in *"$GH_FAIL"*) exit 1 ;; esac
case "$*" in
  *"repo view"*) echo owner/repo ;;
  *"issue view"*"--json labels"*) case "$*" in *" 11 "*) echo '{"labels":[{"name":"triage:ready-for-human"}]}' ;; *) echo '{"labels":[]}' ;; esac ;;
  *"issue view"*"--json body"*) echo '{"body":"Goal"}' ;;
  *"issue view"*"--json comments"*) echo '{"comments":[]}' ;;
  *"pr list"*"feat/12-"*) echo '[{"number":99}]' ;;
  *"pr list"*) echo '[]' ;;
esac
"#;

const BOARD: &str = r#"#!/usr/bin/env bash
[ "$1" = list-ready ] || exit 1
cat <<'JSON'
[{"id":"10","title":"t10","priority":"P1","github_issue":"10"},
 {"id":"11","title":"t11","priority":"P0","github_issue":"11"},
 {"id":"12","title":"t12","priority":"P0","github_issue":"12"}
JSON
# A foam-only card (no GitHub issue): a slug id.
[ -z "$WATCH_SLUG" ] || echo ',{"id":"foam-only","title":"slug","priority":"P2"}'
echo ']'
"#;

fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn run(args: &[&str], agent: Option<&str>) -> (i32, String, String, std::path::PathBuf) {
    run_with(args, agent, "")
}

/// `gh_fail`: the stub `gh` exits 1 on calls containing it.
fn run_with(args: &[&str], agent: Option<&str>, gh_fail: &str) -> (i32, String, String, std::path::PathBuf) {
    run_full(args, agent, gh_fail, false)
}

/// `slug`: the board also lists a foam-only card (no GitHub issue).
fn run_full(args: &[&str], agent: Option<&str>, gh_fail: &str, slug: bool) -> (i32, String, String, std::path::PathBuf) {
    let tag = format!("{}{}{}", agent.unwrap_or("none"), gh_fail.replace(' ', "-"), if slug { "-slug" } else { "" });
    let root = std::env::temp_dir().join(format!("watch-cli-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (bin, repo, home) = (root.join("bin"), root.join("repo"), root.join("home"));
    for d in [&bin, &repo, &home] {
        std::fs::create_dir_all(d).unwrap();
    }
    script(&bin.join("gh"), GH);
    script(&root.join("board.sh"), BOARD);
    // A card per issue: the spec resolves from it (no plan or brief needed).
    let cards = repo.join("foam/board");
    std::fs::create_dir_all(&cards).unwrap();
    for n in [10, 11, 12] {
        let text = format!("---\ntitle: t{n}\nstatus: ready\npriority: P1\ngithub_issue: {n}\n---\n\n## Goal\n\nx\n\n## Acceptance\n\n- [ ] y\n");
        std::fs::write(cards.join(format!("{n}-card.md")), text).unwrap();
    }
    std::fs::write(cards.join("foam-only.md"), "---\ntitle: slug\nstatus: ready\npriority: P2\n---\n\n## Goal\n\nx\n\n## Acceptance\n\n- [ ] y\n").unwrap();
    for a in [&["init", "-q"][..], &["add", "."][..], &["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-qm", "i"][..]] {
        assert!(Command::new("git").current_dir(&repo).args(a).status().unwrap().success());
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cdamux"));
    cmd.args(["run", "--watch", "--repo"]).arg(&repo).args(args);
    cmd.env("CDAMUX_HOME", &home).env("PATH", path).env("ORCH_FOAM_BOARD", root.join("board.sh"));
    cmd.env_remove("CDAMUX_AGENT_ID").env_remove("ORCH_AGENT").env_remove("GH_REPO").env("GH_FAIL", gh_fail);
    // Pin the cap and the watch knobs: the cap defaults to 1 and an orch session exports its own,
    // so the foam-only test (two cards start) passed or failed with the caller's env.
    cmd.env("ORCH_MAX_PARALLEL", "2").env_remove("ORCH_WATCH_LEASE_SECS").env_remove("ORCH_WATCH_POLL_SECS");
    cmd.env("WATCH_SLUG", if slug { "1" } else { "" });
    if let Some(a) = agent {
        cmd.env("ORCH_AGENT", a);
    }
    let o = cmd.output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), home)
}

#[test]
fn without_an_agent_it_exits_2() {
    let (rc, _, err, _) = run(&["--once", "--dry-run"], None);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("ORCH_AGENT is not set"), "{err}");
}

#[test]
fn once_dry_run_lists_the_eligible_ids_and_claims_nothing() {
    let (rc, out, err, home) = run(&["--once", "--dry-run"], Some("true"));
    assert_eq!(rc, 0, "{err}");
    assert_eq!(out.trim(), "10", "only #10 is eligible: {err}");
    assert!(err.contains("skip #11 (ready-for-human)"), "{err}");
    assert!(err.contains("skip #12 (open PR on feat/12-issue-12)"), "{err}");
    let events: String = walk(&home).iter().filter_map(|p| std::fs::read_to_string(p).ok()).collect();
    assert!(!events.contains("task.claim") && !events.contains("enqueue"), "nothing is claimed or queued");
}

/// A foam-only slug skips the labels lookup (`gh issue view` would fail on it) but an open PR on
/// its branch still holds it.
#[test]
fn a_foam_only_card_is_eligible_without_a_labels_lookup() {
    let (rc, out, err, _) = run_full(&["--once", "--dry-run"], Some("true"), "issue view foam-only", true);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(out.trim(), "10\nfoam-only", "{err}");
}

#[test]
fn a_failed_lookup_starts_nothing() {
    for (gh_fail, why) in [("--json labels", "labels lookup failed"), ("pr list", "open-PR lookup failed")] {
        let (rc, out, err, _) = run_with(&["--once", "--dry-run"], Some("true"), gh_fail);
        assert_eq!(rc, 0, "{err}");
        assert_eq!(out.trim(), "", "nothing starts: {err}");
        assert!(err.contains(&format!("skip #10 ({why}; fail closed)")), "{err}");
    }
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] })
        .collect()
}

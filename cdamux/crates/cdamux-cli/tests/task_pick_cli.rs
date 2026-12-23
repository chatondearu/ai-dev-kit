//! Binary smoke test for `cdamux task pick` and `cdamux run --dry-run` (slug ids: no gh call).

use cdamux_core::hermetic::Command;
use std::path::Path;
use std::process::Output;

fn git(d: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(d)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn repo(name: &str, card: Option<&str>) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("cdamux-pick-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("foam/board")).unwrap();
    std::fs::write(d.join("f"), "x").unwrap();
    if let Some(c) = card {
        std::fs::write(d.join("foam/board/card-x.md"), c).unwrap();
    }
    git(&d, &["init", "-q"]);
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "init"]);
    d
}

fn cdamux(args: &[&str], repo: &Path) -> Output {
    // A stub agent: without one, `run --dry-run` asks the real claude CLI for its model.
    Command::new(env!("CARGO_BIN_EXE_cdamux")).args(args).arg("--repo").arg(repo).env("ORCH_AGENT", "true").output().unwrap()
}

const READY: &str = "---\ntitle: \"T\"\nstatus: ready\n---\n\n## Done when\n\n- [ ] a\n";

#[test]
fn pick_and_run_dry_run_print_the_spec_ref() {
    let r = repo("ok", Some(READY));
    let out = cdamux(&["task", "pick", "card-x", "--check"], &r);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("ok card-x: .orch/brief.md (fast, card)"));
    let out = cdamux(&["run", "--issue", "card-x", "--dry-run"], &r);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("spec_ref: .orch/brief.md") && text.contains("lane: fast"), "{text}");
}

#[test]
fn pick_check_names_every_missing_piece_and_exits_1() {
    let r = repo("none", None);
    let out = cdamux(&["task", "pick", "card-x", "--check"], &r);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("missing card-x:") && text.contains("PLAN-card-x-") && text.contains("no foam/board card"), "{text}");
}

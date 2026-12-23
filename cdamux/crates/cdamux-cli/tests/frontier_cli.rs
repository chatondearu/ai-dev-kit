//! `cdamux task frontier` on one fixture table (ADR-029, slice 3 of #681): ids and reasons,
//! reading a stubbed `gh`.

use cdamux_core::hermetic::Command;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// (issue, issue body). #12 and owner/kit#15 are closed, #15 and owner/kit#16 open,
/// owner/missing and #99 unreachable.
const TABLE: &[(u32, &str)] = &[
    (20, "Goal: x\nBlocked by: #12"),
    (21, "Goal: y\nBlocked by: #15"),
    (22, "Goal: z"),
    (30, "Blocked by: owner/kit#15"),
    (31, "Blocked by: owner/kit#16"),
    (32, "Blocked by: owner/missing#9"),
    (33, "Blocked by: owner/kit#15, #15"),
    (34, "Blocked by: #99"),
];

const STUB: &str = r#"#!/usr/bin/env bash
num="$3"
case "$*" in
  *"--json state"*)
    case "$*" in
      *"--repo owner/kit "*) case "$num" in 15) echo CLOSED ;; *) echo OPEN ;; esac; exit 0 ;;
      *"--repo owner/missing "*) exit 1 ;;
    esac
    case "$num" in 12) echo CLOSED ;; 99) exit 1 ;; *) echo OPEN ;; esac ;;
esac
"#;

fn stub_dir(root: &Path) -> std::path::PathBuf {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("gh"), STUB).unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn sorted(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.lines().map(str::to_string).collect();
    v.sort_by_key(|l| l.split(' ').nth(1).and_then(|n| n.parse::<u32>().ok()));
    v
}

#[test]
fn task_frontier_on_the_fixture_table() {
    let tmp = tempfile::tempdir().unwrap();
    let path = format!("{}:{}", stub_dir(tmp.path()).display(), std::env::var("PATH").unwrap());
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        let out = Command::new(bin).args(args).env("CDAMUX_HOME", &home).env("PATH", &path).env_remove("CDAMUX_AGENT_ID").output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    for (n, body) in TABLE {
        run(&["task", "create", "--title", &format!("t{n}"), "--github-issue", &n.to_string(), "--body", body]);
    }
    let lines = sorted(&run(&["task", "frontier", "--repo", tmp.path().to_str().unwrap(), "--gh-repo", "owner/repo"]));
    assert_eq!(
        lines,
        [
            "ready 20",
            "waiting 21 15",
            "ready 22",
            "ready 30",
            "waiting 31 owner/kit#16",
            "waiting 32 missing:owner/missing#9",
            "waiting 33 15",
            "waiting 34 missing:99",
        ]
    );
}

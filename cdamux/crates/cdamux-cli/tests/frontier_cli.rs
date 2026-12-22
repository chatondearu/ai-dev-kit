//! `cdamux task frontier` against `lib/frontier.sh` on one fixture table (ADR-029, slice 3
//! of #681): same ids, same reasons, both reading the same stubbed `gh`.

use cdamux_core::hermetic::Command;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// (issue, issue body): the shared fixture. #12 and owner/kit#15 are closed, #15 and
/// owner/kit#16 open, owner/missing and #99 unreachable.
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

const STUB: &str = r#"#!/bin/bash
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

/// The bash side, as `ready N` / `waiting N reason` lines in table order.
fn bash_lines(path: &str) -> Vec<String> {
    let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/core/cda-dev/scripts/lib/frontier.sh");
    let mut script = format!("source '{}'\n", lib.display());
    // Bodies come from the fixture; states fall through to the stub `gh` on PATH.
    script += "gh() {\n  if [[ \"$*\" == *'--json body'* ]]; then\n    case \"$3\" in\n";
    for (n, body) in TABLE {
        let json = serde_json::json!({ "body": body }).to_string().replace('\'', "'\\''");
        script += &format!("      {n}) printf '%s\\n' '{json}' ;;\n");
    }
    script += "    esac\n  else command gh \"$@\"; fi\n}\n";
    let ids: Vec<String> = TABLE.iter().map(|(n, _)| n.to_string()).collect();
    script += &format!("orch_frontier_partition owner/repo {}\n", ids.join(" "));
    script += "for i in \"${FRONTIER_IDS[@]}\"; do echo \"ready $i\"; done\n";
    script += "for i in \"${!HELD_IDS[@]}\"; do echo \"waiting ${HELD_IDS[$i]} ${HELD_REASON[$i]}\"; done\n";
    let out = Command::new("bash").args(["-c", &script]).env("PATH", path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    sorted(&String::from_utf8_lossy(&out.stdout))
}

fn sorted(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.lines().map(str::to_string).collect();
    v.sort_by_key(|l| l.split(' ').nth(1).and_then(|n| n.parse::<u32>().ok()));
    v
}

#[test]
fn task_frontier_equals_lib_frontier_sh_on_the_shared_table() {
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
    let rust = sorted(&run(&["task", "frontier", "--repo", tmp.path().to_str().unwrap(), "--gh-repo", "owner/repo"]));
    let bash = bash_lines(&path);
    assert_eq!(rust, bash, "cdamux task frontier drifted from lib/frontier.sh");
    assert!(rust.contains(&"waiting 32 missing:owner/missing#9".to_string()), "{rust:?}");
    assert!(rust.contains(&"waiting 34 missing:99".to_string()), "{rust:?}");
}

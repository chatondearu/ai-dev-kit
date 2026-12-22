//! `cdamux verify` end to end under a temp CDAMUX_HOME (PLAN-679 slice 1): resolution and
//! the untrusted allowlist through the binary, the `verify.start` / `verify.end` pair with
//! its class, and the retry prompt. The resolution table itself is in `verify.rs`.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::path::Path;
use std::process::Output;

struct Lab {
    home: tempfile::TempDir,
    repo: tempfile::TempDir,
}

impl Lab {
    fn new(agents: &str) -> Self {
        let lab = Lab { home: tempfile::tempdir().unwrap(), repo: tempfile::tempdir().unwrap() };
        std::fs::write(lab.repo.path().join("AGENTS.md"), agents).unwrap();
        lab
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .arg("verify")
            .args(args)
            .arg("--repo")
            .arg(self.repo.path())
            .env("CDAMUX_HOME", self.home.path())
            .env_remove("ORCH_VERIFY")
            .env_remove("ORCH_VERIFY_TRUST")
            .env_remove("ORCH_ALLOW_NO_VERIFY")
            .env_remove("ORCH_RUN_ID")
            .output()
            .expect("spawn cdamux")
    }

    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home.path().join("log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .filter(|v: &Value| v["type"].as_str().is_some_and(|t| t.starts_with("verify.")))
            .collect()
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn a_run_leaves_start_and_end_with_level_rc_and_class() {
    let lab = Lab::new("verify-slice: echo hi\nverify-pr: echo nope; exit 3\n");
    let out = lab.run(&["--level", "slice"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "hi\n");
    let evs = lab.events();
    let types: Vec<_> = evs.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["verify.start", "verify.end"]);
    let end = &evs[1]["data"];
    assert_eq!((end["level"].as_str(), end["rc"].as_i64(), end["class"].as_str()), (Some("slice"), Some(0), Some("ok")));
    assert_eq!(end["cmd_ref"], "AGENTS.md:verify-slice");
    assert_eq!(evs[1]["cause"], evs[0]["id"], "end answers start");
    let log = end["log_ref"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(log).unwrap(), "hi\n");

    let out = lab.run(&["--level", "pr"]);
    assert_eq!(out.status.code(), Some(3));
    let end = lab.events().pop().unwrap();
    assert_eq!((end["data"]["rc"].as_i64(), end["data"]["class"].as_str()), (Some(3), Some("product")));
}

#[test]
fn a_host_lab_failure_is_classed_hostlab_with_its_detail() {
    let lab = Lab::new("verify-slice: echo 'ci-local: step \"lab up\" failed'; exit 1\n");
    let out = lab.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    let end = lab.events().pop().unwrap();
    assert_eq!((end["data"]["class"].as_str(), end["data"]["detail"].as_str()), (Some("hostlab"), Some("lab-up")));
}

#[test]
fn a_block_stops_at_its_first_failing_command() {
    let lab = Lab::new("## Verify\n```bash\nfalse\necho reached\n```\n");
    let out = lab.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!text(&out.stdout).contains("reached"));
}

#[test]
fn untrusted_refuses_a_command_outside_the_allowlist_and_runs_nothing() {
    let lab = Lab::new("verify-slice: touch pwned.log\nverify: echo also\n");
    let out = lab.run(&["--trust", "untrusted"]);
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    assert!(err.contains("refusing non-allowlisted verify (untrusted): touch pwned.log"), "{err}");
    assert!(!Path::new(&lab.repo.path().join("pwned.log")).exists());
    assert!(lab.events().is_empty(), "a refused run writes no event");

    // An allowlisted command still runs; so does a free-form level hiding an allowlisted verify:.
    std::fs::create_dir(lab.repo.path().join("scripts")).unwrap();
    std::fs::write(lab.repo.path().join("scripts/verify.sh"), "echo suite\n").unwrap();
    std::fs::write(lab.repo.path().join("AGENTS.md"), "verify-slice: touch pwned.log\nverify: bash scripts/verify.sh\n").unwrap();
    let out = lab.run(&["--trust", "untrusted"]);
    assert_eq!(text(&out.stdout), "suite\n", "{}", text(&out.stderr));
    assert!(!lab.repo.path().join("pwned.log").exists());
}

#[test]
fn no_command_fails_closed_and_print_shows_none() {
    let lab = Lab::new("# nothing here\n");
    let out = lab.run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("orch: allow-no-verify"));
    assert!(lab.events().is_empty());
    let out = lab.run(&["--print"]);
    assert_eq!(text(&out.stdout), "verify[worker]: (none)\nverify[pr]: (none)\nverify[gate]: (none)\n");
}

#[test]
fn print_mirrors_orch_print_verify() {
    let lab = Lab::new("verify-slice: echo dry-slice\nverify-gate: echo dry-gate\n");
    let out = lab.run(&["--print"]);
    assert_eq!(text(&out.stdout), "verify[worker]: echo dry-slice\nverify[pr]: (none)\nverify[gate]: echo dry-gate\n");
}

#[test]
fn retry_prompt_appends_the_log_tail() {
    let lab = Lab::new("");
    let root = lab.repo.path();
    std::fs::write(root.join("p.md"), "fix\n").unwrap();
    std::fs::write(root.join("v.log"), "boom\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
        .args(["verify", "retry-prompt", "--prompt"])
        .arg(root.join("p.md"))
        .arg("--wt")
        .arg(root)
        .arg("--log")
        .arg(root.join("v.log"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let dest = text(&out.stdout);
    assert_eq!(dest.trim(), root.join(".orch/worker-prompt-retry.md").display().to_string());
    assert_eq!(std::fs::read_to_string(dest.trim()).unwrap(), "fix\n\n\n## Previous verify output (failed)\n\n```\nboom\n```\n");
}

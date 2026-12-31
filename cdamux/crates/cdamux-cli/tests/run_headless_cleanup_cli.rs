//! `cdamux run cleanup` and `cdamux run --mode headless` through the binary (translations of
//! the former cleanup and headless bash tests).

use cdamux_core::hermetic::Command;
use std::path::Path;
use std::process::Output;

fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success());
}

fn repo() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    for a in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"], &["commit", "-q", "--allow-empty", "-m", "init"]] {
        git(&repo, a);
    }
    (dir, repo)
}

fn cdamux(home: &Path) -> std::process::Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cdamux"));
    // The stub agents are no known client: no boundary to give them (`run_guarded_cli.rs`).
    c.env("CDAMUX_HOME", home).env("ORCH_UNGUARDED", "1").env_remove("ORCH_AGENT").env_remove("ORCH_VERIFY").env_remove("ORCH_GRAPH_VERIFY");
    c
}

fn write_exec(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn cleanup_is_dry_run_by_default_then_applies() {
    let (d, repo) = repo();
    let wt = repo.join(".orch/worktrees/1-issue-1");
    git(&repo, &["worktree", "add", "-q", "-b", "feat/cleanup-test", wt.to_str().unwrap()]);
    std::fs::create_dir_all(repo.join(".orch/worktrees/plain")).unwrap();

    let out: Output = cdamux(d.path()).args(["run", "cleanup", "--repo"]).arg(&repo).output().unwrap();
    assert!(out.status.success());
    let so = text(&out.stdout);
    assert!(so.contains("dry-run: would remove"), "{so}");
    assert!(so.contains("skip (not a git worktree): plain"), "{so}");
    assert!(wt.join(".git").exists(), "dry-run removed the worktree");

    let out = cdamux(d.path()).args(["run", "cleanup", "--apply", "--repo"]).arg(&repo).output().unwrap();
    assert!(out.status.success());
    assert!(!wt.exists(), "worktree still present after --apply");
    assert!(repo.join(".orch/worktrees/plain").exists());
}

#[test]
fn headless_dry_run_writes_the_prompt_and_runs_nothing() {
    let (d, repo) = repo();
    std::fs::write(repo.join("AGENTS.md"), "verify: true\n").unwrap();
    let out = cdamux(d.path()).args(["run", "--mode", "headless", "--prompt", "noop", "--agent", "exit 1", "--dry-run", "--repo"]).arg(&repo).output().unwrap();
    let so = text(&out.stdout);
    assert!(out.status.success(), "{so}{}", text(&out.stderr));
    assert!(so.contains("verify[worker]: true"), "{so}");
    assert!(so.contains("dry-run: skip agent invoke"), "{so}");
    assert!(repo.join(".orch/headless/prompt.md").is_file());
}

#[test]
fn headless_usage_errors_exit_2() {
    let (d, repo) = repo();
    for extra in [&[][..], &["--prompt", "x", "--sandbox"]] {
        let out = cdamux(d.path()).args(["run", "--mode", "headless", "--agent", "true", "--repo"]).arg(&repo).args(extra).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{extra:?}: {}", text(&out.stderr));
    }
}

#[test]
fn headless_run_passes_once_the_verifier_approves() {
    let (d, repo) = repo();
    std::fs::write(repo.join("AGENTS.md"), "verify: true\n").unwrap();
    let agent = d.path().join("stub-agent");
    write_exec(&agent, "#!/usr/bin/env bash\ncase \"$(cat)\" in *\"Verifier (grounding node)\"*) mkdir -p .orch; touch .orch/verifier-ok ;; esac\nexit 0\n");
    // The verifier template ships with the kit: point the run at the repo's copy.
    let tpl = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/core/cda-dev/prompts/verifier.md");
    let out = cdamux(d.path())
        .args(["run", "--mode", "headless", "--prompt", "noop", "--max-iter", "1", "--agent"])
        .arg(&agent)
        .arg("--repo")
        .arg(&repo)
        .env("ORCH_VERIFIER_PROMPT", tpl)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}{}", text(&out.stdout), text(&out.stderr));
    assert!(repo.join(".orch/verifier-prompt.md").is_file());
}

#[test]
fn headless_run_records_usage_with_role_and_tier_or_unknown() {
    let (d, repo) = repo();
    std::fs::write(repo.join("AGENTS.md"), "verify: true\n").unwrap();
    let tpl = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/core/cda-dev/prompts/verifier.md");
    // A client cdamux reads (claude) and one it cannot (a custom stub).
    let result = r#"{"type":"result","subtype":"success","total_cost_usd":0.5,"usage":{"input_tokens":7,"output_tokens":9}}"#;
    let approve = "case \"$(cat)\" in *\"Verifier (grounding node)\"*) mkdir -p .orch; touch .orch/verifier-ok ;; esac";
    // One home: both runs share a repo, so an agent id, and the silent one must still count.
    let home = d.path().join("home");
    for (name, print) in [("claude", format!("echo '{result}'")), ("stub-agent", "true".into())] {
        let agent = d.path().join(name);
        write_exec(&agent, &format!("#!/usr/bin/env bash\n[ \"$1\" = --version ] && {{ echo '9.9.9 (Claude Code)'; exit 0; }}\n{approve}\n{print}\n"));
        let config = d.path().join("claude-config");
        std::fs::create_dir_all(&config).unwrap();
        let trust = format!(r#"{{"projects":{{"{}":{{"hasTrustDialogAccepted":true}}}}}}"#, repo.display());
        std::fs::write(config.join(".claude.json"), trust).unwrap();
        let out = cdamux(&home)
            .args(["run", "--mode", "headless", "--prompt", "noop", "--max-iter", "1", "--agent"])
            .arg(&agent)
            .arg("--repo")
            .arg(&repo)
            .env("ORCH_VERIFIER_PROMPT", &tpl)
            .env("CLAUDE_CONFIG_DIR", &config)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{name}: {}{}", text(&out.stdout), text(&out.stderr));
        let cost = cdamux(&home).args(["cost", "--by", "role-tier", "--json"]).output().unwrap();
        let rows = text(&cost.stdout);
        assert!(rows.contains(r#""role-tier":"worker/medium""#), "{name}: {rows}");
        assert!(rows.contains(r#""input":7"#) && rows.contains(r#""output":9"#), "{name}: {rows}");
        assert_eq!(rows.contains(r#""unreported":1"#), name == "stub-agent", "{name}: {rows}");
    }
}

#[test]
fn headless_crashing_agent_stops_with_4() {
    let (d, repo) = repo();
    std::fs::write(repo.join("AGENTS.md"), "verify: true\n").unwrap();
    let out = cdamux(d.path()).args(["run", "--mode", "headless", "--prompt", "x", "--agent", "exit 3", "--repo"]).arg(&repo).output().unwrap();
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
}

#[test]
fn cleanup_takes_dry_run_and_apply_and_the_last_one_wins() {
    let (d, repo) = repo();
    let wt = repo.join(".orch/worktrees/1-issue-1");
    git(&repo, &["worktree", "add", "-q", "-b", "feat/last-wins", wt.to_str().unwrap()]);
    // The removing order comes last: the earlier cases need the worktree.
    for (flags, removes) in [(&["--dry-run"][..], false), (&["--apply", "--dry-run"], false), (&["--dry-run", "--apply"], true)] {
        let out = cdamux(d.path()).args(["run", "cleanup"]).args(flags).arg("--repo").arg(&repo).output().unwrap();
        assert!(out.status.success(), "{flags:?}: {}", text(&out.stderr));
        assert_eq!(!wt.exists(), removes, "{flags:?}: {}", text(&out.stdout));
    }
}

#[test]
fn headless_rejects_pr_and_an_empty_prompt() {
    let (d, repo) = repo();
    for extra in [&["--prompt", "x", "--pr", "1"][..], &["--prompt", ""]] {
        let out = cdamux(d.path()).args(["run", "--mode", "headless", "--agent", "true", "--dry-run", "--repo"]).arg(&repo).args(extra).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{extra:?}: {}", text(&out.stderr));
    }
}

#[test]
fn headless_detects_the_agent_without_flag_or_env() {
    let (d, repo) = repo();
    std::fs::write(repo.join("AGENTS.md"), "verify: true\n").unwrap();
    let bin = d.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    write_exec(&bin.join("claude"), "#!/bin/sh\nexit 0\n");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let out = cdamux(d.path()).env("PATH", path).args(["run", "--mode", "headless", "--prompt", "noop", "--dry-run", "--repo"]).arg(&repo).output().unwrap();
    assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
    assert!(text(&out.stdout).contains("agent: "), "{}", text(&out.stdout));
}

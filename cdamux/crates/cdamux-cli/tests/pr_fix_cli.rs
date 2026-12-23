//! `cdamux run --mode pr-fix` through the binary with a `gh` stub (translation of
//! `test_pr_fix_gate.sh`: a refused PR never reaches the agent or the checkout).

use cdamux_core::hermetic::Command;
use std::path::Path;
use std::process::Output;

const GH: &str = r#"#!/usr/bin/env bash
case "$*" in
  *"pr view"*headRefName*) printf '{"headRefName":"%s","headRefOid":"abc1234","isCrossRepository":%s,"state":"%s"}' "${GH_STUB_HEAD-feat/x}" "${GH_STUB_CROSS:-false}" "${GH_STUB_STATE:-OPEN}" ;;
  *"repo view"*) echo '{"defaultBranchRef":{"name":"main"}}' ;;
  *"pr view"*reviews*) echo '{"reviews":[],"comments":[],"commits":[{"committedDate":"2026-11-10T10:00:00Z"}]}' ;;
  *"api graphql"*) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}' ;;
  *"pr checks"*) printf '[{"name":"ci","state":"X","bucket":"%s"}]' "${GH_STUB_BUCKET:-pass}" ;;
  *"pr checkout"*) git switch -q "${GH_STUB_HEAD-feat/x}" ;;
  *) exit 0 ;;
esac
"#;

struct Lab {
    dir: tempfile::TempDir,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        write_exec(&bin.join("gh"), GH);
        write_exec(&bin.join("stub-agent"), &format!("#!/usr/bin/env bash\ncat >/dev/null\ntouch {}/agent-ran\n", dir.path().display()));
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"], &["commit", "-q", "--allow-empty", "-m", "init"]] {
            assert!(Command::new("git").arg("-C").arg(&repo).args(args).status().unwrap().success());
        }
        Lab { dir }
    }

    fn run(&self, pr: &str, env: &[(&str, &str)]) -> Output {
        let _ = std::fs::remove_file(self.dir.path().join("agent-ran"));
        let path = format!("{}:{}", self.dir.path().join("bin").display(), std::env::var("PATH").unwrap_or_default());
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(["run", "--mode", "pr-fix", "--pr", pr, "--repo"])
            .arg(self.dir.path().join("repo"))
            .arg("--agent")
            .arg(self.dir.path().join("bin/stub-agent"))
            .env("PATH", path)
            .env("CDAMUX_HOME", self.dir.path().join("home"))
            .env("ORCH_ALLOW_NO_CHECKS", "1")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    fn agent_ran(&self) -> bool {
        self.dir.path().join("agent-ran").exists()
    }

    fn worktrees(&self) -> bool {
        self.dir.path().join("repo/.orch/worktrees").exists()
    }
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
fn refused_prs_exit_1_with_the_bash_message_and_touch_nothing() {
    let lab = Lab::new();
    let table: [(&str, &[(&str, &str)], &str); 4] = [
        ("41", &[("GH_STUB_CROSS", "true")], "blocked: PR 41 is cross-repository (fork); pr-fix only pushes same-repo branches"),
        ("42", &[("GH_STUB_HEAD", "main")], "blocked: PR 42 head branch is the default branch (main); refusing to push onto it"),
        ("43", &[("GH_STUB_HEAD", "")], "blocked: PR 43 metadata unreadable"),
        ("44", &[("GH_STUB_STATE", "MERGED")], "blocked: PR 44 is merged; nothing to fix"),
    ];
    for (pr, env, msg) in table {
        let out = lab.run(pr, env);
        assert_eq!(out.status.code(), Some(1), "PR {pr}: {}", text(&out.stderr));
        assert!(text(&out.stderr).contains(msg), "PR {pr}: {}", text(&out.stderr));
        assert!(!lab.agent_ran() && !lab.worktrees(), "PR {pr} reached the agent or the checkout");
    }
}

/// Red CI, so the run reaches the checkout; the stub head oid then never matches. Unguarded:
/// a guard that can never launch the stub would refuse before the checkout (#1033).
fn red(lab: &Lab) -> Output {
    let prompt = lab.dir.path().join("pr-fix.md");
    std::fs::write(&prompt, "fix").unwrap();
    lab.run("7", &[("ORCH_UNGUARDED", "1"), ("GH_STUB_BUCKET", "fail"),("ORCH_MIN_FREE_GIB", "0"), ("ORCH_PR_FIX_PROMPT", prompt.to_str().unwrap())])
}

fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success(), "git {args:?}");
}

#[test]
fn a_branch_held_by_another_worktree_is_refused_before_any_worktree_is_created() {
    let lab = Lab::new();
    let repo = lab.dir.path().join("repo");
    let kept = lab.dir.path().join("kept");
    git(&repo, &["worktree", "add", "-q", "-b", "feat/x", kept.to_str().unwrap()]);
    std::fs::write(kept.join("wip"), "keep").unwrap();
    let out = red(&lab);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    let want = format!("branch feat/x is checked out in {}", kept.canonicalize().unwrap().display());
    assert!(err.contains(&want), "{err}");
    assert!(!lab.agent_ran() && !repo.join(".orch/worktrees/pr-7-fix").exists());
    assert_eq!(std::fs::read_to_string(kept.join("wip")).unwrap(), "keep");
}

#[test]
fn a_leftover_worktree_on_the_wrong_branch_is_replaced_unless_it_holds_work() {
    let lab = Lab::new();
    let repo = lab.dir.path().join("repo");
    let left = repo.join(".orch/worktrees/pr-7-fix");
    git(&repo, &["branch", "feat/x"]);
    git(&repo, &["worktree", "add", "-q", "-b", "orch/pr-7", left.to_str().unwrap()]);

    std::fs::write(left.join("wip"), "keep").unwrap();
    let err = text(&red(&lab).stderr);
    assert!(err.contains("is not replaced"), "{err}");
    assert_eq!(std::fs::read_to_string(left.join("wip")).unwrap(), "keep");

    std::fs::remove_file(left.join("wip")).unwrap();
    let err = text(&red(&lab).stderr);
    // Past the checkout, on the PR head ref: the head check still applies.
    assert!(err.contains("head diverged"), "{err}");
    let head = std::fs::read_to_string(repo.join(".git/worktrees/pr-7-fix/HEAD")).unwrap();
    assert_eq!(head.trim(), "ref: refs/heads/feat/x");
    assert!(!lab.agent_ran());
}

#[test]
fn nothing_to_fix_is_done_and_a_missing_agent_is_a_usage_error() {
    let lab = Lab::new();
    let out = lab.run("53", &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("done: PR 53 nothing to fix (checks green, no trusted feedback)"));
    assert!(!lab.agent_ran() && !lab.worktrees());

    let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
        .args(["run", "--mode", "pr-fix", "--pr", "1", "--repo"])
        .arg(lab.dir.path().join("repo"))
        // No agent CLI anywhere: a `claude` of the host must never be launched by a test.
        .env("PATH", lab.dir.path().join("home"))
        .env("HOME", lab.dir.path())
        .env("CDAMUX_HOME", lab.dir.path().join("home"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("needs an agent command"));
}

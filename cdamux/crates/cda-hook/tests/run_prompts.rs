//! The commands of the `cdamux run` prompts, judged by the guard a run agent gets (#1035).

use serde_json::json;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Stdio;

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BRANCH: &str = "feat/42-issue-42";

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// The backticked commands of `prompt` that start with `head`, placeholder title filled in.
fn commands(prompt: &str, head: &str) -> Vec<String> {
    prompt
        .lines()
        .flat_map(|l| l.split('`').skip(1).step_by(2))
        .filter(|c| c.starts_with(head))
        .map(|c| c.replace("<title>", "fix: x"))
        .collect()
}

// The only test of this binary: it sets the process environment.
#[test]
fn the_guard_accepts_what_the_run_prompts_say() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    // A consumer repo, and a kit installed as a skill link in the home.
    let (repo, kit, home) = (root.join("repo"), root.join("kit"), root.join("home"));
    let board_rel = "skills/core/cda-kanban/scripts/foam-board.sh";
    fs::create_dir_all(kit.join(board_rel).parent().unwrap()).unwrap();
    fs::write(kit.join(board_rel), "x").unwrap();
    fs::create_dir_all(home.join(".claude/skills")).unwrap();
    symlink(kit.join("skills/core/cda-kanban"), home.join(".claude/skills/cda-kanban")).unwrap();
    fs::create_dir_all(repo.join(".orch")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&repo, &["switch", "-q", "-c", BRANCH]);
    fs::write(repo.join(".orch/pr-body.md"), "x").unwrap();

    std::env::set_var("HOME", &home);
    std::env::remove_var("CLAUDE_CONFIG_DIR");
    std::env::remove_var("ORCH_UNGUARDED");
    let board = cdamux_core::run_issue_host::run_board(&repo).expect("the installed skill");
    assert_eq!(board, kit.join(board_rel));
    let guard_kit = cdamux_core::kit_root().expect("what the renderer gives the guard");

    let template = include_str!("../../../../skills/core/cda-dev/prompts/worker.md");
    let implement = template.replace("{{BRANCH}}", BRANCH).replace("{{BOARD}}", &board.display().to_string());
    let open_pr = cdamux_core::run_issue::open_pr_prompt("42", BRANCH, "main");
    let fix = cdamux_core::run_issue_host::fix_prompt("", "Failed.", BRANCH, "");

    let publish = cdamux_core::run_issue::publish_command(BRANCH);
    let mut lines = vec![format!("{} claim 42", board.display())];
    for (name, prompt, opens_pr) in [("implement", &implement, true), ("open-pr", &open_pr, true), ("ship-fix", &fix, false)] {
        assert!(!prompt.contains("cdamux worker"), "{name} names a helper a run agent cannot use");
        let found = commands(prompt, "git push origin HEAD:refs/heads/");
        assert!(found.contains(&publish), "{name}: {found:?}");
        lines.extend(found);
        let pr = commands(prompt, "gh pr create --title");
        assert_eq!(!pr.is_empty(), opens_pr, "{name}: {pr:?}");
        lines.extend(pr);
    }

    for line in lines {
        let payload = json!({ "tool_name": "Bash", "tool_input": { "command": line }, "cwd": repo });
        let mut child = Command::new(env!("CARGO_BIN_EXE_cda-hook"))
            .args(["push-guard", BRANCH, "main"])
            .args([&repo, &guard_kit])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{line}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

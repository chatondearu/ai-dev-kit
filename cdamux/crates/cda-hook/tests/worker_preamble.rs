//! The commands of the text-guard worker preamble, judged by that worker's boundary: the
//! push guard and the allow / deny rules of its settings.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Stdio;

use cdamux_core::boundary::Guard;
use cdamux_core::preamble::Preamble;

#[path = "../../cdamux-core/src/hermetic.rs"]
mod hermetic;
use hermetic::Command;

const BRANCH: &str = "worker/r1+w/w";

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

/// Claude rule match: `*` is any run of characters.
fn matches(rule: &str, command: &str) -> bool {
    let Some(pattern) = rule.strip_prefix("Bash(").and_then(|p| p.strip_suffix(')')) else { return false };
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return command == pattern;
    }
    let Some(mut rest) = command.strip_prefix(parts[0]) else { return false };
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    rest.ends_with(parts[parts.len() - 1])
}

/// The backticked command lines of `prompt`, placeholders filled in.
fn commands(prompt: &str, worktree: &str) -> Vec<String> {
    prompt
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|c| c.contains(' ') && !c.starts_with("--"))
        .map(|c| {
            [
                ("<your spawn branch>", BRANCH),
                ("<default>", "main"),
                ("<abs path>", worktree),
                ("<that sha>", "0123456789012345678901234567890123456789"),
                ("<file>", ".orch/pr-body.md"),
                ("<untracked file>", "scratch.txt"),
                ("<script>", "test"),
                ("<command>", "cargo test"),
                ("<id>", "42"),
                ("<PR url or none> · checks <green/pending/red/none> · <one line>", "PR none"),
                ("…", "x"),
            ]
            .iter()
            .fold(c.to_string(), |c, (from, to)| c.replace(from, to))
        })
        .collect()
}

// The only test of this binary: it sets the process environment.
#[test]
fn the_text_guard_accepts_what_its_preamble_says() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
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
    fs::write(repo.join("scratch.txt"), "x").unwrap();

    std::env::set_var("HOME", &home);
    std::env::remove_var("CLAUDE_CONFIG_DIR");
    std::env::remove_var("ORCH_UNGUARDED");
    let kit = cdamux_core::kit_root().expect("what the renderer gives the guard");
    let board = kit.join(board_rel).display().to_string();

    let prompt = Preamble {
        parent: "a-orch1",
        client: "claude",
        guard: Guard::Text,
        open_net: false,
        linux: true,
        publish: true,
        cdamux: "/bin/cdamux",
        board: &board,
    }
    .render();
    // The other subcommands of the board line are quoted without the script's path.
    let lines: Vec<String> = commands(&prompt, &repo.display().to_string())
        .into_iter()
        .map(|c| match c.split(' ').next() {
            Some("path" | "set-status") => format!("{board} {}", c.replace("<status>", "in-review")),
            _ => c,
        })
        .chain(["list-ready", "reconcile"].map(|sub| format!("{board} {sub}")))
        .collect();
    assert!(lines.len() >= 17, "{lines:?}");

    let settings = cdamux_core::worker_settings_json_with(
        BRANCH,
        "main",
        &repo.display().to_string(),
        &kit.display().to_string(),
        env!("CARGO_BIN_EXE_cda-hook"),
        false,
        &cdamux_core::SettingsExtra::default(),
    )
    .unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let rules = |key: &str| -> Vec<String> {
        settings["permissions"][key].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect()
    };
    let (allow, deny) = (rules("allow"), rules("deny"));

    for line in lines {
        assert!(allow.iter().any(|r| matches(r, &line)), "not allowed: {line}");
        assert!(!deny.iter().any(|r| matches(r, &line)), "denied: {line}");
        let payload = json!({ "tool_name": "Bash", "tool_input": { "command": line }, "cwd": repo });
        let mut child = Command::new(env!("CARGO_BIN_EXE_cda-hook"))
            .args(["push-guard", BRANCH, "main"])
            .args([&repo, &kit])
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

//! `cdamux worker spawn --agent <acp block>` through the binary, on a throwaway tmux server
//! (ADR-030): the whole spawn path (client lookup, sandbox, first prompt, `acp run` typed in
//! the pane) with a fake ACP CLI in shell. A `msg send` is a second `session/prompt` turn.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;
use std::time::{Duration, Instant};

#[path = "../../cdamux-core/tests/common/tmux_lab.rs"]
mod tmux_lab;

/// Answers `initialize`, `session/new` and `session/prompt` (a usage update, `end_turn`).
const FAKE_ACP: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=${line#*\"id\":}; id=${id%%,*}
  case "$line" in
    *'"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}}" ;;
    *'"session/new"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s1\"}}" ;;
    *'"session/prompt"'*)
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"usage_update","used":42,"size":100}}}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
  esac
done
"#;

fn which(bin: &str) -> Option<String> {
    Command::new("sh")
        .args(["-c", &format!("command -v {bin}")])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn turn_kinds(log: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| e["actor"]["client"] == "acp")
        .filter_map(|e| e["type"].as_str().map(str::to_string))
        .collect()
}

fn wait_for_turns(log: &Path, turns: usize) -> Vec<String> {
    let start = Instant::now();
    loop {
        let kinds = turn_kinds(log);
        if kinds.iter().filter(|k| *k == "agent.turn").count() >= turns || start.elapsed() > Duration::from_secs(20) {
            return kinds;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn an_acp_block_spawns_under_the_sandbox_and_a_msg_is_a_prompt_turn() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let tmp = tmux_lab::short_tempdir();
    let root = tmp.path().canonicalize().unwrap();
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let _server = tmux_lab::TmuxLab::new(&real_tmux, "worker-acp", &root);
    std::fs::write(bin.join("tmux"), _server.script("/dev/null")).unwrap();
    std::fs::set_permissions(bin.join("tmux"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    // The sandbox reads the worktree, not `$TMPDIR`: the fake CLI is a tracked file.
    std::fs::write(repo.join("fake-acp.sh"), FAKE_ACP).unwrap();
    git(&repo, &["add", "fake-acp.sh"]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    std::fs::create_dir_all(root.join("config/cdamux")).unwrap();
    std::fs::write(
        root.join("config/cdamux/config.toml"),
        "schema_version = 1\n[worktrees]\nmin_free_gib = 0\n[agents.claude]\ncommand = \"claude\"\n[agents.fake]\nclient = \"acp\"\ncommand = \"sh fake-acp.sh\"\n",
    )
    .unwrap();

    let home = root.join("state");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let run = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .current_dir(&repo)
            .env("PATH", &path)
            .env("SHELL", "/bin/sh")
            .env("HOME", root.join("user"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("CDAMUX_HOME", &home)
            .env("CDAMUX_WAKE_QUIET_SECS", "1")
            .env("TMUX_TMPDIR", &root)
            .env_remove("TMUX")
            .env("CDAMUX_AGENT_ID", "a-orch9")
            .output()
            .expect("cdamux")
    };
    let orch = r#"{"id":"a-orch9","client":"claude","host":"c-orch","role":"orchestrator"}"#;
    assert!(run(&["state", "set", "agents", "a-orch9", orch]).status.success());
    // The orchestrator's session must exist: the worker is spawned beside it.
    assert!(Command::new("tmux")
        .args(["new-session", "-d", "-s", "c-orch", "-c"])
        .arg(&repo)
        .args(["sh", "-c", "sleep 120"])
        .env("PATH", &path)
        .env("TMUX_TMPDIR", &root)
        .env("SHELL", "/bin/sh")
        .env("HOME", root.join("user"))
        .env_remove("TMUX")
        .status()
        .unwrap()
        .success());

    std::fs::write(root.join("spec.md"), "say hello\n").unwrap();
    let spec = root.join("spec.md").display().to_string();
    let out = run(&["worker", "spawn", "w", "--agent", "fake", "--prompt-file", &spec]);
    // A host without a working sandbox (Linux without bubblewrap user namespaces) refuses.
    if String::from_utf8_lossy(&out.stderr).contains("--guard=sandbox") {
        eprintln!("no working sandbox on this host: skipped");
        return;
    }
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));

    // The first prompt (preamble) is turn 1, run by the bridge under the sandbox.
    let log = home.join("log/events.jsonl");
    let kinds = wait_for_turns(&log, 1);
    let pane = Command::new("tmux")
        .args(["capture-pane", "-p", "-J", "-t", "=w:"])
        .env("PATH", &path)
        .env("TMUX_TMPDIR", &root)
        .env_remove("TMUX")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    assert!(
        kinds.iter().any(|k| k == "usage") && kinds.iter().any(|k| k == "agent.turn"),
        "{kinds:?}\nlog: {}\npane: {pane}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );

    // A message wakes the pane: the wake line is a second `session/prompt` turn.
    let sent = run(&["msg", "send", "--from", "a-orch9", "--to", "w", "--kind", "relay", "hello-acp"]);
    assert!(sent.status.success(), "{sent:?}");
    let kinds = wait_for_turns(&log, 2);
    assert_eq!(kinds.iter().filter(|k| *k == "agent.turn").count(), 2, "{kinds:?}");
    // One per turn, after the spawn's `unreported` marker.
    assert_eq!(kinds.iter().filter(|k| *k == "usage").count(), 3, "{kinds:?}");
}

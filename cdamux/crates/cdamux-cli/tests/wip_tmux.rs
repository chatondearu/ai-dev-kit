//! `cdamux worker spawn --from-wip` through the binary, on a throwaway tmux server.

use cdamux_core::hermetic::Command;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;

#[path = "../../cdamux-core/tests/common/tmux_lab.rs"]
mod tmux_lab;

fn which(bin: &str) -> Option<String> {
    Command::new("sh")
        .args(["-c", &format!("command -v {bin}")])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn from_wip_refuses_early_then_hands_the_work_over() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let tmp = tmux_lab::short_tempdir();
    let root = tmp.path().canonicalize().unwrap();
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(&real_tmux, "wip", &root);
    for (name, script) in [
        ("tmux", server.script("/dev/null")),
        ("claude", "#!/bin/sh\nexec sleep 30\n".to_string()),
    ] {
        std::fs::write(bin.join(name), script).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("file"), "one\n").unwrap();
    git(&repo, &["add", "file"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    // The worker's source repo is trusted in the test Claude config (#531).
    std::fs::create_dir(root.join("claude")).unwrap();
    let trusted = format!(r#"{{"projects":{{"{}":{{"hasTrustDialogAccepted":true}}}}}}"#, repo.display());
    std::fs::write(root.join("claude/.claude.json"), trusted).unwrap();

    // No disk guard: the test host may have less free space than the default floor.
    std::fs::create_dir_all(root.join("config/cdamux")).unwrap();
    std::fs::write(root.join("config/cdamux/config.toml"), "schema_version = 1\n[worktrees]\nmin_free_gib = 0\n[agents.claude]\ncommand = \"claude\"\n[agents.cursor]\ncommand = \"claude\"\n").unwrap();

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
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", &root)
            .env_remove("TMUX")
            .env("CDAMUX_AGENT_ID", "a-orch9")
            .output()
            .expect("spawn cdamux")
    };
    let orch = r#"{"id":"a-orch9","client":"claude","host":"c-orch","role":"orchestrator"}"#;
    assert!(run(&["state", "set", "agents", "a-orch9", orch]).status.success());

    std::fs::write(root.join("spec.md"), "finish it\n").unwrap();
    let spec = format!("--prompt-file={}", root.join("spec.md").display());
    let refused = |args: &[&str], why: &str| {
        let out = run(&[&["worker", "spawn", "w", "--from-wip", "--guard=text", &spec], args].concat());
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success() && err.contains(why), "{args:?}: {err}");
        assert_eq!(git(&repo, &["branch", "--format=%(refname:short)"]), "main\n", "{args:?}");
        assert!(!home.join("worktrees").exists() && !home.join("prompts").exists(), "{args:?}");
        let rec = run(&["state", "get", "agents", "a-orch9"]);
        assert!(!String::from_utf8_lossy(&rec.stdout).contains("\"run\""), "{args:?}: no run minted");
    };
    refused(&[], "no uncommitted change");
    std::fs::write(repo.join("file"), "two\n").unwrap();
    std::fs::write(repo.join("new"), "n\n").unwrap();
    refused(&["--here"], "drop --here");
    refused(&["--agent", "cursor"], "Claude-only");
    // The sandbox (the default) cannot read the patch under $CDAMUX_HOME.
    let out = run(&["worker", "spawn", "w", "--from-wip"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--from-wip needs --guard=text"), "{out:?}");

    let status = git(&repo, &["status", "--porcelain"]);
    let out = run(&["worker", "spawn", "w", "--from-wip", "--guard=text", &spec]);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("wip: 2 file(s) from "), "{stdout}");
    let cleanup = format!("git -C {} stash push -u -m cdamux-wip-w", repo.display());
    assert!(stdout.lines().any(|l| l == cleanup), "{stdout}");
    assert_eq!(git(&repo, &["status", "--porcelain"]), status, "checkout untouched");
    // The new worktree inherited the repo's Claude trust (#531).
    let config = std::fs::read_to_string(root.join("claude/.claude.json")).unwrap();
    assert!(config.contains(&format!("{}/worktrees/", home.display())), "{config}");

    let patch = std::fs::read_dir(home.join("wip"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "patch"))
        .expect("patch file");
    let prompt = std::fs::read_to_string(home.join("prompts/c-w.md")).unwrap();
    assert!(prompt.contains(&format!("git apply {}", patch.display())), "{prompt}");

    let socket = Command::new(bin.join("tmux"))
        .args(["display-message", "-p", "#{socket_path}"])
        .env("TMUX_TMPDIR", &root)
        .env_remove("TMUX")
        .output()
        .unwrap();
    let socket = String::from_utf8_lossy(&socket.stdout);
    assert!(socket.starts_with(root.to_str().unwrap()), "refusing kill-server: {socket}");
    let _ = Command::new(bin.join("tmux")).arg("kill-server").env("TMUX_TMPDIR", &root).env_remove("TMUX").status();
}

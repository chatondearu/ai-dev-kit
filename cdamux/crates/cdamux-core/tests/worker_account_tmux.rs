//! `worker spawn --account` (PRD-513) on a throwaway tmux server: the worker runs with the
//! account's `CLAUDE_CONFIG_DIR` and still gets the ADR-019 boundary flags.

mod common;

use cdamux_core::{
    env_lock, list_workers, spawn_worker, state_get, state_set, AgentEntry, AgentsConfig, StateKind,
    WorkerError, WorkerSpawnRequest,
};
use cdamux_core::hermetic::Command;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

#[path = "common/tmux_lab.rs"]
mod tmux_lab;

fn which(bin: &str) -> Option<String> {
    Command::new("sh")
        .args(["-c", &format!("command -v {bin}")])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// What the stub `claude` of the last spawn saw, once it has written it.
fn stub_saw(bin: &Path) -> String {
    let (cfg, args) = (bin.join("claude.cfg"), bin.join("claude.args"));
    let start = Instant::now();
    loop {
        let text = std::fs::read_to_string(&cfg).unwrap_or_default();
        let args_text = std::fs::read_to_string(&args).unwrap_or_default();
        if (!text.is_empty() && !args_text.is_empty()) || start.elapsed() > Duration::from_secs(5) {
            return format!("{text}\n{args_text}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn worker_runs_on_the_flag_then_inherited_then_default_account() {
    let (Some(real_tmux), Some(_)) = (which("tmux"), which("git")) else {
        eprintln!("tmux or git not on PATH: skipped");
        return;
    };
    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let exe = |path: &Path, body: String| {
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let server = tmux_lab::TmuxLab::new(&real_tmux, "account", tmp.path());
    exe(&bin.join("tmux"), server.script("/dev/null"));
    // Stub agent CLI: record the config dir and the args it was started with.
    exe(
        &bin.join("claude"),
        "#!/bin/sh\nprintf '%s' \"$CLAUDE_CONFIG_DIR\" > \"$0.cfg\"\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexec sleep 30\n".into(),
    );

    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("README"), "x").unwrap();
    git(&repo, &["add", "README"]);
    git(&repo, &["commit", "-m", "init"]);

    let (work, perso) = (tmp.path().join("acct-work"), tmp.path().join("acct-perso dir"));
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&perso).unwrap();
    common::trust_claude(&work, &repo);
    common::trust_claude(&perso, &repo);
    // An account whose config does not trust the repo.
    let untrusted = tmp.path().join("acct-untrusted");
    std::fs::create_dir(&untrusted).unwrap();
    // A permissive settings.json is refused: it would reopen the worker allowlist.
    let widened = tmp.path().join("acct-widened");
    std::fs::create_dir(&widened).unwrap();
    std::fs::write(widened.join("settings.json"), r#"{"permissions":{"allow":["Bash(*)"]}}"#).unwrap();

    let _env = env_lock();
    common::use_test_cda_hook();
    std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let _env = tmux_lab::hermetic(tmp.path());
    std::env::set_var("CDAMUX_HOME", tmp.path().join("cdamux"));
    std::env::remove_var("TMUX");

    assert!(Command::new("tmux")
        .args(["new-session", "-d", "-s", "c-orch", "-c", repo.to_str().unwrap(), "sh", "-c", "sleep 60"])
        .status()
        .unwrap()
        .success());
    let orch = |account: Option<&str>| {
        let doc = serde_json::json!({
            "id": "a-orch1", "client": "claude", "host": "c-orch", "role": "orchestrator",
            "parent": null, "run": null, "status": "idle", "account": account,
        });
        state_set(StateKind::Agents, "a-orch1", &doc).unwrap();
    };
    orch(None);

    let agents = AgentsConfig {
        claude: Some(AgentEntry {
            command: "claude".into(),
            accounts: [("work", &work), ("perso", &perso), ("widened", &widened), ("untrusted", &untrusted)]
                .into_iter()
                .map(|(l, d)| (l.to_string(), d.display().to_string()))
                .collect(),
            default_account: Some("work".into()),
            ..Default::default()
        }),
        ..AgentsConfig::default()
    };
    let wt_root = tmp.path().join("wts");
    let spec = tmp.path().join("spec.md");
    std::fs::write(&spec, "do the thing\n").unwrap();
    let spawn = |name: &str, account: Option<&str>| {
        let _ = std::fs::remove_file(bin.join("claude.cfg"));
        let _ = std::fs::remove_file(bin.join("claude.args"));
        spawn_worker(WorkerSpawnRequest {
            name,
            caller_id: "a-orch1",
            agent: None,
            prompt_file: Some(&spec),
            here: false,
            repo: None,
            worktree_root: Some(&wt_root),
            agents: &agents,
            cwd: &repo,
            max_workers: 0,
            min_free_gib: 0,
            launch: None,
            web: false,
            guard: cdamux_core::boundary::Guard::Text,
            planner: false,
            account,
            from_wip: false,
        })
    };
    let check = |name: &str, account: Option<&str>, want: &str| {
        let out = spawn(name, account).unwrap_or_else(|e| panic!("{name}: {e}"));
        let saw = stub_saw(&bin);
        let (cfg, args) = saw.split_once('\n').unwrap();
        assert_eq!(cfg, if want == "work" { work.to_str().unwrap() } else { perso.to_str().unwrap() }, "{name}");
        // The boundary is untouched by the account.
        assert!(args.starts_with("--permission-mode\ndontAsk\n--settings\n"), "{name}: {args}");
        assert_eq!(out.account.as_deref(), Some(want));
        let doc = state_get(StateKind::Agents, &out.agent_id).unwrap().unwrap();
        assert_eq!(doc["account"], want, "{name}: recorded for restore");
    };

    // Nothing named anywhere: the configured default.
    check("w-default", None, "work");
    // The flag beats the default.
    check("w-flag", Some("perso"), "perso");
    // The caller's account is inherited (ADR-010) and beats the default; the flag beats both.
    orch(Some("perso"));
    check("w-inherit", None, "perso");
    check("w-override", Some("work"), "work");

    // Refused before anything is spawned: no worktree, no tmux session, no new worker.
    orch(None);
    let before = list_workers("a-orch1").unwrap().len();
    for (name, label, why) in [
        ("w-bad", "nope", "unknown account"),
        ("w-wide", "widened", "ADR-019"),
        // Refused by the trust preflight (#531), after the worktree was added: removed again.
        ("w-untrusted", "untrusted", "not a trusted Claude folder"),
    ] {
        match spawn(name, Some(label)) {
            Err(WorkerError::Other(msg)) => assert!(msg.contains(why), "{label}: {msg}"),
            other => panic!("{label}: expected a refusal, got {other:?}"),
        }
        assert!(!wt_root.read_dir().unwrap().any(|r| r.unwrap().path().join(name).exists()), "{name}: worktree left");
    }
    assert_eq!(list_workers("a-orch1").unwrap().len(), before);

    let sock = Command::new("tmux").args(["display-message", "-p", "#{socket_path}"]).output().unwrap();
    let sock = String::from_utf8_lossy(&sock.stdout);
    assert!(sock.contains(tmp.path().to_str().unwrap()), "refusing kill-server: socket {sock} not under temp");
    let _ = Command::new("tmux").arg("kill-server").status();
    std::env::remove_var("TMUX_TMPDIR");
    std::env::remove_var("CDAMUX_HOME");
}

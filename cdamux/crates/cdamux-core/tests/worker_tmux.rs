//! Worker spawn|ls|peek + msg targeting on a throwaway tmux server.

mod common;

use cdamux_core::{
    env_lock, list_workers, msg_send, peek_worker, spawn_worker, state_get, state_set, AgentsConfig,
    AgentEntry, StateKind, WorkerSpawnRequest, DEFAULT_WAKE_QUIET_SECS,
};
use cdamux_core::hermetic::Command;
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

fn tmux(args: &[&str]) -> String {
    let out = Command::new("tmux").args(args).output().expect("tmux");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn wait_for_pane(session: &str, needle: &str) -> String {
    let start = Instant::now();
    loop {
        let text = tmux(&[
            "capture-pane",
            "-p",
            "-J",
            "-t",
            &format!("={session}:"),
        ]);
        if text.contains(needle) || start.elapsed() > Duration::from_secs(5) {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn spawn_ls_peek_and_msg_by_name() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let Some(git) = which("git") else {
        eprintln!("git not on PATH: skipped");
        return;
    };
    let _ = git;

    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(&real_tmux, "worker", tmp.path());
    let wrapper = bin.join("tmux");
    std::fs::write(&wrapper, server.script("/dev/null")).unwrap();
    // Stub agent CLI: print its args (the first prompt arrives on the command
    // line) and keep the pane alive so peek / msg paste work.
    let stub = bin.join("claude");
    std::fs::write(
        &stub,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" | tee \"$0.args\"\nexec sleep 30\n",
    )
    .unwrap();
    // The guard binary the rendered settings name (found on PATH; never run here).
    let cda_hook = bin.join("cda-hook");
    std::fs::write(&cda_hook, "#!/bin/sh\nexit 2\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    for f in [&wrapper, &stub, &cda_hook] {
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    assert!(Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "init", "-b", "main"])
        .status()
        .unwrap()
        .success());
    std::fs::write(repo.join("README"), "x").unwrap();
    assert!(Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "add", "README"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap(),
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-m",
            "init",
        ])
        .status()
        .unwrap()
        .success());

    let _env = env_lock();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    std::env::set_var("PATH", &path);
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let _env = tmux_lab::hermetic(tmp.path());
    std::env::set_var("CDAMUX_HOME", tmp.path().join("cdamux"));
    std::env::remove_var("TMUX");
    std::env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("claude"));
    common::trust_claude(&tmp.path().join("claude"), &repo);

    assert!(Command::new("tmux")
        .args([
            "new-session",
            "-d",
            "-s",
            "c-orch",
            "-c",
            repo.to_str().unwrap(),
            "sh",
            "-c",
            "sleep 60",
        ])
        .status()
        .unwrap()
        .success());

    state_set(
        StateKind::Agents,
        "a-orch1",
        &serde_json::json!({
            "id": "a-orch1",
            "client": "claude",
            "host": "c-orch",
            "role": "orchestrator",
            "parent": null,
            "run": null,
            "status": "idle"
        }),
    )
    .unwrap();

    let agents = AgentsConfig {
        default: "claude".into(),
        claude: Some(AgentEntry {
            command: "claude".into(),
            resume: None,
            enabled: true,
            ..Default::default()
        }),
        cursor: None,
        opencode: None,
        pi: None,
        antigravity: None,
        codex: None,
        grok: None,
        custom: Default::default(),
        factory: None,
        gemini: None,
    };
    let prompt = tmp.path().join("prompt.txt");
    std::fs::write(&prompt, "hello-worker-spawn").unwrap();

    let wt_root = tmp.path().join("wts");
    let out = spawn_worker(WorkerSpawnRequest {
        name: "api",
        caller_id: "a-orch1",
        agent: None,
        prompt_file: Some(&prompt),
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
        account: None,
        from_wip: false,
    })
    .expect("spawn worker");
    assert!(!out.agent_id.is_empty(), "missing agent id");
    assert_eq!(out.name, "api");
    assert!(out.run.starts_with("r-"));
    assert_eq!(out.path, wt_root.join(&out.run).join("api"));
    let branch = Command::new("git")
        .args(["-C", out.path.to_str().unwrap(), "branch", "--show-current"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&branch.stdout).trim(),
        cdamux_core::worker_branch(&out.run, "api")
    );

    let orch = state_get(StateKind::Agents, "a-orch1").unwrap().unwrap();
    assert_eq!(orch["run"], out.run);

    let worker = state_get(StateKind::Agents, &out.agent_id).unwrap().unwrap();
    assert_eq!(worker["role"], "worker");
    assert_eq!(worker["parent"], "a-orch1");
    assert_eq!(worker["name"], "api");
    assert_eq!(worker["run"], out.run);
    assert_eq!(worker["host"], out.host);
    // Pinned at spawn: restore accepts no other branch.
    assert_eq!(worker["branch"], cdamux_core::worker_branch(&out.run, "api"));
    assert_eq!(
        worker["repo"].as_str().map(std::path::Path::new),
        Some(repo.canonicalize().unwrap()).as_deref() // macOS: /tmp -> /private/tmp
    );
    // The created worktree is registered: `worker clean` targets it, and only it (Q13).
    assert_eq!(
        worker["cwd"].as_str().map(std::path::Path::new),
        Some(out.path.as_path())
    );
    let git_dir = Command::new("git")
        .args(["-C", out.path.to_str().unwrap(), "rev-parse", "--absolute-git-dir"])
        .output()
        .unwrap();
    let git_dir = std::path::PathBuf::from(String::from_utf8_lossy(&git_dir.stdout).trim());
    assert!(
        git_dir.join(cdamux_core::MANAGED_MARKER).is_file(),
        "spawned worktree carries the managed marker"
    );

    let rows = list_workers("a-orch1").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "api");
    assert_ne!(rows[0].status.as_deref(), Some("dormant"), "live host is not dormant");

    let prompt_pane = wait_for_pane(&out.host, "hello-worker-spawn");
    assert!(
        prompt_pane.contains("hello-worker-spawn"),
        "first --prompt-file message missing from pane: {prompt_pane}"
    );
    assert!(
        // Its closing line: the pane keeps the end of the first message.
        prompt_pane.contains("Board cards:"),
        "worker preamble missing from pane: {prompt_pane}"
    );
    // ADR-019: claude workers start in dontAsk with the rendered allowlist + push guard.
    let settings = tmp.path().join("cdamux/settings").join(format!("{}.json", out.host));
    let args = std::fs::read_to_string(bin.join("claude.args")).unwrap();
    assert!(args.starts_with("--permission-mode\ndontAsk\n--settings\n"), "{args}");
    assert!(args.contains(&settings.display().to_string()), "{args}");
    let rendered: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert!(rendered["permissions"]["deny"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("Bash(gh pr merge *)")));
    // No origin → default branch unknown → no push allowed (fail closed).
    let allow = rendered["permissions"]["allow"].as_array().unwrap();
    assert!(!allow.iter().any(|r| r.as_str().unwrap().starts_with("Bash(git push")), "{rendered}");
    let hook = rendered["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
    assert!(hook.contains("cda-hook' push-guard ") && hook.ends_with(" || exit 2"), "{hook}");
    // L4: state is owner-only.
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&tmp.path().join("cdamux")), 0o700);
    assert_eq!(mode(&settings), 0o600);
    assert_eq!(mode(&tmp.path().join("cdamux/prompts").join(format!("{}.md", out.host))), 0o600);
    let peek = peek_worker("a-orch1", "api", 20).unwrap();
    // Pane wrap can split the paste across lines; flatten whitespace for the check.
    let peek_flat: String = peek.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        peek_flat.contains("hello-worker-spawn"),
        "peek missing first message: {peek}"
    );

    let woken = msg_send(
        "a-orch1",
        "api",
        "relay",
        "hello-by-name",
        None,
        // Freshly spawned pane: inject a quiet window so the wake line is allowed.
        Some(Some(DEFAULT_WAKE_QUIET_SECS)),
    )
    .unwrap();
    assert_eq!(woken.delivery_word(), "woken");
    // Only the wake line reaches the pane, never the body (no turn hooks in this stub).
    let pane = wait_for_pane(&out.host, "📨 1 message — cdamux msg read --ack");
    assert!(pane.contains("📨 1 message — cdamux msg read --ack"), "worker pane missing wake line: {pane}");
    assert!(!pane.contains("hello-by-name"), "body typed into the worker pane: {pane}");

    // `worker reap`: an unfinished worker stays; a `done` one stays while its PR is open,
    // and goes once nothing is left (no commit of its own, no PR). The worktree stays.
    use cdamux_core::{reap_workers, PrState, Verdict};
    let live = || {
        Command::new("tmux")
            .args(["has-session", "-t", &format!("={}", out.host)])
            .status()
            .unwrap()
            .success()
    };
    let none = |_: &std::path::Path, _: &str| PrState::None;
    let kept = reap_workers("a-orch1", false, &none).unwrap();
    assert!(matches!(kept[0].verdict, Verdict::Keep("not finished")), "{kept:?}");
    cdamux_core::state_append(StateKind::Agents, &out.agent_id, &serde_json::json!({"status": "done"}))
        .unwrap();
    let open = |_: &std::path::Path, _: &str| PrState::Open;
    let kept = reap_workers("a-orch1", false, &open).unwrap();
    assert!(matches!(kept[0].verdict, Verdict::Keep("PR open")), "{kept:?}");
    let dry = reap_workers("a-orch1", true, &none).unwrap();
    assert!(matches!(dry[0].verdict, Verdict::Clean(_)), "{dry:?}");
    assert!(live(), "dry-run killed the session");
    let reaped = reap_workers("a-orch1", false, &none).unwrap();
    assert_eq!(reaped.len(), 1);
    assert!(
        matches!(reaped[0].verdict, Verdict::Clean("no commit of its own, no PR")) && reaped[0].error.is_none(),
        "{reaped:?}"
    );
    assert!(!live(), "reaped worker session still live");
    assert!(out.path.is_dir(), "reap must leave the worktree");
    assert!(reap_workers("a-orch1", false, &none).unwrap().is_empty());

    // Dormant (session gone), no `done`: only its PRs prove the work is over, and a
    // removed worktree leaves the pinned branch to ask about.
    let pinned = cdamux_core::worker_branch(&out.run, "api");
    let merged = |_: &std::path::Path, b: &str| if b == pinned { PrState::Merged } else { PrState::None };
    let gone = tmp.path().join("gone-worktree");
    for (id, cwd) in [("a-kept", &out.path), ("a-removed", &gone)] {
        let doc = serde_json::json!({"id": id, "name": id, "host": id, "role": "worker",
            "parent": "a-orch1", "status": "working", "cwd": cwd, "repo": repo, "branch": pinned});
        state_set(StateKind::Agents, id, &doc).unwrap();
    }
    let kept = reap_workers("a-orch1", false, &none).unwrap();
    assert!(kept.iter().all(|i| matches!(i.verdict, Verdict::Keep(_))), "{kept:?}");
    let open = reap_workers("a-orch1", false, &open).unwrap();
    assert!(open.iter().all(|i| matches!(i.verdict, Verdict::Keep("PR open"))), "{open:?}");
    // Another branch's merged PR proves nothing without `done`.
    cdamux_core::state_append(StateKind::Agents, "a-kept", &serde_json::json!({"branch": "worker/other"})).unwrap();
    let own = |_: &std::path::Path, b: &str| if b == pinned { PrState::Merged } else { PrState::None };
    let pass = reap_workers("a-orch1", true, &own).unwrap();
    assert!(matches!(pass[0].verdict, Verdict::Keep("no done, no PR")), "{pass:?}");
    cdamux_core::state_append(StateKind::Agents, "a-kept", &serde_json::json!({"branch": pinned})).unwrap();
    // Unmerged commits on another branch keep the worker, merged pinned branch or not.
    let git = |args: &[&str]| {
        assert!(Command::new("git").arg("-C").arg(&out.path).args(args).status().unwrap().success(), "git {args:?}");
    };
    git(&["switch", "-q", "-c", "follow-up"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "follow-up"]);
    for status in ["working", "done"] {
        cdamux_core::state_append(StateKind::Agents, "a-kept", &serde_json::json!({"status": status})).unwrap();
        let pass = reap_workers("a-orch1", true, &own).unwrap();
        assert!(matches!(pass[0].verdict, Verdict::Keep("no PR, own commits not merged")), "{status}: {pass:?}");
    }
    cdamux_core::state_append(StateKind::Agents, "a-kept", &serde_json::json!({"status": "working"})).unwrap();
    git(&["switch", "-q", &pinned]);
    // `done` with a removed worktree still keeps an open PR.
    cdamux_core::state_append(StateKind::Agents, "a-removed", &serde_json::json!({"status": "done"})).unwrap();
    let still_open = |_: &std::path::Path, _: &str| PrState::Open;
    let pass = reap_workers("a-orch1", false, &still_open).unwrap();
    assert!(matches!(pass[1].verdict, Verdict::Keep("PR open")), "{pass:?}");
    // Blocked: listed, never killed, merged PR or not.
    cdamux_core::state_append(StateKind::Agents, "a-kept", &serde_json::json!({"status": "blocked"})).unwrap();
    let pass = reap_workers("a-orch1", false, &merged).unwrap();
    assert!(matches!(pass[0].verdict, Verdict::Keep("blocked")) && pass[0].detail.is_some(), "{pass:?}");
    assert!(matches!(pass[1].verdict, Verdict::Clean("no git checkout")) && pass[1].error.is_none(), "{pass:?}");
    cdamux_core::state_append(StateKind::Agents, "a-kept", &serde_json::json!({"status": "working"})).unwrap();
    let pass = reap_workers("a-orch1", false, &merged).unwrap();
    assert_eq!(pass.len(), 1, "a killed record is not listed again: {pass:?}");
    assert!(matches!(pass[0].verdict, Verdict::Clean("PR merged")) && pass[0].error.is_none(), "{pass:?}");

    let sock = tmux(&["display-message", "-p", "#{socket_path}"]);
    assert!(
        sock.contains(tmp.path().to_str().unwrap_or("___")),
        "refusing kill-server: socket {sock} not under temp"
    );
    let _ = Command::new("tmux").args(["kill-server"]).status();
}

#[test]
fn spawn_repo_from_non_git_caller_cwd() {
    let Some(real_tmux) = which("tmux") else {
        eprintln!("tmux not on PATH: skipped");
        return;
    };
    let Some(_) = which("git") else {
        eprintln!("git not on PATH: skipped");
        return;
    };

    let tmp = tmux_lab::short_tempdir();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let server = tmux_lab::TmuxLab::new(&real_tmux, "worker-repo", tmp.path());
    let wrapper = bin.join("tmux");
    std::fs::write(&wrapper, server.script("/dev/null")).unwrap();
    let stub = bin.join("claude");
    std::fs::write(&stub, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexec sleep 30\n").unwrap();
    let cda_hook = bin.join("cda-hook");
    std::fs::write(&cda_hook, "#!/bin/sh\nexit 2\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    for f in [&wrapper, &stub, &cda_hook] {
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let target = tmp.path().join("target-repo");
    std::fs::create_dir(&target).unwrap();
    assert!(Command::new("git")
        .args(["-C", target.to_str().unwrap(), "init", "-b", "main"])
        .status()
        .unwrap()
        .success());
    std::fs::write(target.join("README"), "x").unwrap();
    assert!(Command::new("git")
        .args(["-C", target.to_str().unwrap(), "add", "README"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-C",
            target.to_str().unwrap(),
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-m",
            "init",
        ])
        .status()
        .unwrap()
        .success());

    let _env = env_lock();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    std::env::set_var("PATH", &path);
    std::env::set_var("TMUX_TMPDIR", tmp.path());
    let _env = tmux_lab::hermetic(tmp.path());
    std::env::set_var("CDAMUX_HOME", tmp.path().join("cdamux"));
    std::env::remove_var("TMUX");
    std::env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("claude"));
    common::trust_claude(&tmp.path().join("claude"), &target);

    assert!(Command::new("tmux")
        .args([
            "new-session",
            "-d",
            "-s",
            "c-orch",
            "-c",
            outside.to_str().unwrap(),
            "sh",
            "-c",
            "sleep 60",
        ])
        .status()
        .unwrap()
        .success());

    state_set(
        StateKind::Agents,
        "a-orch-global",
        &serde_json::json!({
            "id": "a-orch-global",
            "client": "claude",
            "host": "c-orch",
            "role": "orchestrator",
            "parent": null,
            "run": null,
            "status": "idle"
        }),
    )
    .unwrap();

    let agents = AgentsConfig {
        default: "claude".into(),
        claude: Some(AgentEntry {
            command: "claude".into(),
            resume: None,
            enabled: true,
            ..Default::default()
        }),
        cursor: None,
        opencode: None,
        pi: None,
        antigravity: None,
        codex: None,
        grok: None,
        custom: Default::default(),
        factory: None,
        gemini: None,
    };
    let wt_root = tmp.path().join("wts");
    let spec = tmp.path().join("spec.md");
    std::fs::write(&spec, "do the thing\n").unwrap();
    let out = spawn_worker(WorkerSpawnRequest {
        name: "cross",
        caller_id: "a-orch-global",
        agent: None,
        prompt_file: Some(&spec),
        here: false,
        repo: Some(&target),
        worktree_root: Some(&wt_root),
        agents: &agents,
        cwd: &outside,
        max_workers: 0,
        min_free_gib: 0,
        launch: None,
        web: false,
        guard: cdamux_core::boundary::Guard::Text,
        planner: false,
        account: None,
        from_wip: false,
    })
    .expect("spawn into --repo from non-git cwd");

    assert!(out.path.starts_with(&wt_root));
    let branch = Command::new("git")
        .args(["-C", out.path.to_str().unwrap(), "branch", "--show-current"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&branch.stdout).trim(),
        cdamux_core::worker_branch(&out.run, "cross")
    );

    let worker = state_get(StateKind::Agents, &out.agent_id).unwrap().unwrap();
    assert_eq!(worker["parent"], "a-orch-global");
    assert_eq!(
        worker["repo"].as_str().map(std::path::Path::new),
        Some(target.canonicalize().unwrap()).as_deref()
    );

    let run = state_get(StateKind::Runs, &out.run).unwrap().unwrap();
    // Run repo stays the orchestrator's cwd (outside), not the target.
    assert_eq!(
        run["repo"].as_str().map(std::path::Path::new),
        Some(outside.as_path())
    );

    let sock = tmux(&["display-message", "-p", "#{socket_path}"]);
    assert!(
        sock.contains(tmp.path().to_str().unwrap_or("___")),
        "refusing kill-server: socket {sock} not under temp"
    );
    let _ = Command::new("tmux").args(["kill-server"]).status();
}

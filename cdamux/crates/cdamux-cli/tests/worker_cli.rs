//! Binary smoke for `cdamux worker ls|peek` error paths.

use cdamux_core::hermetic::Command;

#[test]
fn worker_requires_cdamux_agent_id() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let out = Command::new(bin)
        .args(["worker", "ls"])
        .env("CDAMUX_HOME", tmp.path())
        .env_remove("CDAMUX_AGENT_ID")
        .output()
        .expect("spawn");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("CDAMUX_AGENT_ID"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn worker_ls_empty_under_caller() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("CDAMUX_AGENT_ID", "a-orch9")
            .output()
            .expect("spawn cdamux")
    };
    assert!(run(&[
        "state",
        "set",
        "agents",
        "a-orch9",
        r#"{"id":"a-orch9","client":"claude","host":"c-orch","role":"orchestrator"}"#,
    ])
    .status
    .success());
    let ls = run(&["worker", "ls"]);
    assert!(ls.status.success(), "{}", String::from_utf8_lossy(&ls.stderr));
    assert!(String::from_utf8_lossy(&ls.stdout).trim().is_empty());
}

/// `worker ls` lists live sessions only; `--all` adds the recorded ones whose session is
/// gone, never a killed record (no host). `worker reap` handles the dormant ones and lists
/// a blocked one with its ask. No tmux server under the temp `TMUX_TMPDIR`.
#[test]
fn worker_ls_live_by_default_all_on_demand() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        let out = Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", tmp.path())
            .env_remove("TMUX")
            .env("CDAMUX_AGENT_ID", "a-orch9")
            .output()
            .expect("spawn cdamux");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    run(&["state", "set", "agents", "a-orch9", r#"{"id":"a-orch9","host":"c-orch","role":"orchestrator"}"#]);
    run(&[
        "state",
        "set",
        "agents",
        "a-gone1",
        r#"{"id":"a-gone1","name":"old","host":"gone-host","role":"worker","parent":"a-orch9","status":"done"}"#,
    ]);
    run(&[
        "state",
        "set",
        "agents",
        "a-killed",
        r#"{"id":"a-killed","host":"","role":"worker","parent":"a-orch9","status":"error"}"#,
    ]);
    assert_eq!(run(&["worker", "ls"]), "");
    assert_eq!(run(&["worker", "ls", "--all"]), "gone-host\tdormant\n");
    // No path, no branch: nothing proves the work is over.
    assert_eq!(
        run(&["worker", "reap"]),
        "keep gone-host (path unknown)\nworker reap: killed 0 of 1 worker(s)\n"
    );
    assert!(run(&["state", "get", "agents", "a-gone1"]).contains("gone-host"));

    run(&["state", "append", "agents", "a-gone1", r#"{"status":"working"}"#]);
    run(&["msg", "send", "--to", "a-orch9", "--from", "a-gone1", "--kind", "ask", "which\nbase?"]);
    let out = run(&["worker", "reap"]);
    assert!(out.starts_with("keep gone-host (blocked: m-"), "{out}");
    assert!(out.contains(" unanswered ") && out.contains(": which base?)\n"), "{out}");

    // Dormant and done with a cwd that is no git checkout: killed.
    let cwd = serde_json::json!({"status": "done", "cwd": tmp.path().join("removed")}).to_string();
    run(&["state", "append", "agents", "a-gone1", &cwd]);
    assert_eq!(
        run(&["worker", "reap", "--dry-run"]),
        "would kill a-gone1 gone-host (no git checkout)\nworker reap: would kill 1 of 1 worker(s) (dry-run)\n"
    );
    assert_eq!(
        run(&["worker", "reap"]),
        "killed a-gone1 gone-host (no git checkout)\nworker reap: killed 1 of 1 worker(s)\n"
    );
    assert_eq!(run(&["worker", "ls", "--all"]), "");
}

/// `cdamux digest` (ADR-023 rule 4): the recorded worker is listed dormant (no tmux
/// server), an unread ask is due and stays unread; `--agent` names the caller.
#[test]
fn digest_lists_recorded_workers_and_acks_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        let out = Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", tmp.path())
            .env_remove("TMUX")
            .env_remove("CDAMUX_AGENT_ID")
            .output()
            .expect("spawn cdamux");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    run(&["state", "set", "agents", "a-orch9", r#"{"id":"a-orch9","host":"c-orch","role":"orchestrator"}"#]);
    run(&[
        "state",
        "set",
        "agents",
        "a-w1",
        r#"{"id":"a-w1","name":"fix","host":"fix","role":"worker","parent":"a-orch9","status":"working"}"#,
    ]);
    run(&["msg", "send", "--to", "a-orch9", "--from", "a-w1", "--kind", "ask", "which base?"]);
    let out = run(&["digest", "--agent", "a-orch9"]);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("inbox: 1 unread — 1 ask (m-"), "{out}");
    assert!(lines[1].starts_with("ask m-") && lines[1].contains(" · fix · ") && lines[1].ends_with(" · which base?"), "{out}");
    // `msg send --kind ask` marked the worker blocked.
    assert!(lines[2].starts_with("worker fix · blocked · dormant · ") && lines[2].contains(" · last ask "), "{out}");
    assert_eq!(run(&["msg", "read", "--agent", "a-orch9"]).lines().count(), 1, "digest must not ack");

    let no_id = Command::new(bin).args(["digest"]).env("CDAMUX_HOME", &home).env_remove("CDAMUX_AGENT_ID").output().unwrap();
    assert_eq!(no_id.status.code(), Some(2));
}

/// `worker gh-read` and `worker note` hand their flags to the allowlist (clap keeps none of
/// them) and act for a recorded worker only.
#[test]
fn worker_reads_take_their_flags_and_need_a_worker_record() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["gh-read", "run", "view", "1", "--log-failed"][..],
        &["gh-read", "issue", "list", "--state=all", "--limit", "5"],
        &["note", "query", "--folder", "foam", "--limit=5"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .arg("worker")
            .args(args)
            .env("CDAMUX_HOME", tmp.path())
            .env("CDAMUX_AGENT_ID", "a-none")
            .output()
            .expect("spawn cdamux");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
        assert!(err.contains("no agent record"), "{args:?}: {err}");
    }
}

#[test]
fn worker_peek_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("CDAMUX_AGENT_ID", "a-orch9")
            .output()
            .expect("spawn cdamux")
    };
    assert!(run(&[
        "state",
        "set",
        "agents",
        "a-orch9",
        r#"{"id":"a-orch9","client":"claude","host":"c-orch","role":"orchestrator"}"#,
    ])
    .status
    .success());
    let peek = run(&["worker", "peek", "missing"]);
    assert_eq!(peek.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&peek.stderr).contains("not found"),
        "{}",
        String::from_utf8_lossy(&peek.stderr)
    );
}

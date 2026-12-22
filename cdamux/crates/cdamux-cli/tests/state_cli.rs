//! Binary smoke test for `cdamux state set|get|append|gc` under a temp CDAMUX_HOME.

use cdamux_core::hermetic::Command;
use std::fs;
use std::time::{Duration, SystemTime};

/// Private tmux server under the test's temp dir (gc now needs a reachable server and
/// must never read the live one). `None` when tmux is missing: the test is skipped.
struct PrivateTmux(std::path::PathBuf);

impl PrivateTmux {
    fn start(dir: &std::path::Path) -> Option<Self> {
        let ok = Command::new("tmux")
            .args(["new-session", "-d", "-s", "keep", "sleep", "120"])
            .env("TMUX_TMPDIR", dir)
            .env_remove("TMUX")
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("tmux unavailable: skipped");
        }
        ok.then(|| Self(dir.to_path_buf()))
    }
}

impl Drop for PrivateTmux {
    fn drop(&mut self) {
        let tmux = |args: &[&str]| {
            Command::new("tmux").args(args).env("TMUX_TMPDIR", &self.0).env_remove("TMUX").output()
        };
        let sock = tmux(&["display-message", "-p", "#{socket_path}"])
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        if sock.contains(self.0.to_str().unwrap_or("___")) {
            let _ = tmux(&["kill-server"]);
        }
    }
}

#[test]
fn state_set_get_append_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");

    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .output()
            .expect("spawn cdamux")
    };

    let set = run(&[
        "state",
        "set",
        "agents",
        "a-cli01",
        r#"{"id":"a-cli01","client":"claude"}"#,
    ]);
    assert!(
        set.status.success(),
        "set: {}",
        String::from_utf8_lossy(&set.stderr)
    );

    let get = run(&["state", "get", "agents", "a-cli01"]);
    assert!(get.status.success(), "get: {}", String::from_utf8_lossy(&get.stderr));
    let out = String::from_utf8_lossy(&get.stdout);
    assert!(out.contains("claude"), "{out}");

    let append = run(&["state", "append", "agents", "a-cli01", r#"{"status":"idle"}"#]);
    assert!(
        append.status.success(),
        "append: {}",
        String::from_utf8_lossy(&append.stderr)
    );

    let get2 = run(&["state", "get", "agents", "a-cli01"]);
    assert!(get2.status.success());
    let out2 = String::from_utf8_lossy(&get2.stdout);
    assert!(out2.contains("idle"), "{out2}");
    assert!(out2.contains("claude"), "{out2}");
    assert!(home.join("agents/a-cli01.json").is_file());
}

#[test]
fn state_gc_archives_old_done_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(_tmux) = PrivateTmux::start(tmp.path()) else {
        return;
    };
    let home = tmp.path().join("home");
    let cfg = tmp.path().join("config.toml");
    fs::write(
        &cfg,
        "schema_version = 1\n[state]\nretention_days = 14\n",
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_cdamux");

    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", tmp.path())
            .env_remove("TMUX")
            .env("CDAMUX_CONFIG", &cfg)
            .output()
            .expect("spawn cdamux")
    };

    let set = run(&[
        "state",
        "set",
        "agents",
        "a-oldgc",
        r#"{"id":"a-oldgc","status":"done"}"#,
    ]);
    assert!(
        set.status.success(),
        "set: {}",
        String::from_utf8_lossy(&set.stderr)
    );
    let path = home.join("agents/a-oldgc.json");
    let mtime = SystemTime::now() - Duration::from_secs(20 * 24 * 60 * 60);
    fs::File::open(&path).unwrap().set_modified(mtime).unwrap();

    let gc = run(&["state", "gc"]);
    assert!(
        gc.status.success(),
        "gc: {}",
        String::from_utf8_lossy(&gc.stderr)
    );
    let out = String::from_utf8_lossy(&gc.stdout);
    assert!(out.contains("a-oldgc"), "{out}");
    assert!(!path.exists());
    assert!(home.join("archive/agents/a-oldgc.json").is_file());
}

#[test]
fn state_gc_unrestorable_archives_fresh_error_keeps_live() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(_tmux) = PrivateTmux::start(tmp.path()) else {
        return;
    };
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", tmp.path())
            .env_remove("TMUX")
            .output()
            .expect("spawn cdamux")
    };

    let stale = run(&[
        "state",
        "set",
        "agents",
        "a-stale",
        r#"{"id":"a-stale","role":"orchestrator","status":"error","host":""}"#,
    ]);
    assert!(stale.status.success(), "{}", String::from_utf8_lossy(&stale.stderr));
    let live = run(&[
        "state",
        "set",
        "agents",
        "a-live",
        r#"{"id":"a-live","role":"orchestrator","status":"working","host":"c-global"}"#,
    ]);
    assert!(live.status.success(), "{}", String::from_utf8_lossy(&live.stderr));

    let gc = run(&["state", "gc", "--unrestorable"]);
    assert!(gc.status.success(), "gc: {}", String::from_utf8_lossy(&gc.stderr));
    let out = String::from_utf8_lossy(&gc.stdout);
    assert!(out.contains("a-stale"), "{out}");
    assert!(!out.contains("a-live"), "{out}");
    assert!(!home.join("agents/a-stale.json").exists());
    assert!(home.join("agents/a-live.json").is_file());
    assert!(home.join("archive/agents/a-stale.json").is_file());
}

#[test]
fn state_gc_sweep_orphans_dry_run_then_finalize() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(_tmux) = PrivateTmux::start(tmp.path()) else {
        return;
    };
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");

    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("TMUX_TMPDIR", tmp.path())
            .env_remove("TMUX")
            .output()
            .expect("spawn cdamux")
    };

    let set = run(&[
        "state",
        "set",
        "agents",
        "a-orphan",
        r#"{"id":"a-orphan","host":"definitely-not-a-live-tmux-session","status":"working"}"#,
    ]);
    assert!(
        set.status.success(),
        "set: {}",
        String::from_utf8_lossy(&set.stderr)
    );

    let dry = run(&["state", "gc", "--sweep-orphans", "--dry-run"]);
    assert!(
        dry.status.success(),
        "dry-run: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let dry_out = String::from_utf8_lossy(&dry.stdout);
    assert!(dry_out.contains("would finalize"), "{dry_out}");
    assert!(dry_out.contains("a-orphan"), "{dry_out}");
    let still = fs::read_to_string(home.join("agents/a-orphan.json")).unwrap();
    assert!(still.contains("working"), "{still}");

    let sweep = run(&["state", "gc", "--sweep-orphans"]);
    assert!(
        sweep.status.success(),
        "sweep: {}",
        String::from_utf8_lossy(&sweep.stderr)
    );
    let after = fs::read_to_string(home.join("agents/a-orphan.json")).unwrap();
    assert!(after.contains(r#""status": "error""#) || after.contains(r#""status":"error"#), "{after}");
}

#[test]
fn state_gc_aborts_when_tmux_unavailable() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");

    let set = Command::new(bin)
        .args([
            "state",
            "set",
            "agents",
            "a-notmux",
            r#"{"id":"a-notmux","status":"done"}"#,
        ])
        .env("CDAMUX_HOME", &home)
        .output()
        .expect("spawn cdamux");
    assert!(set.status.success());
    let path = home.join("agents/a-notmux.json");
    let mtime = SystemTime::now() - Duration::from_secs(20 * 24 * 60 * 60);
    fs::File::open(&path).unwrap().set_modified(mtime).unwrap();

    let gc = Command::new(bin)
        .args(["state", "gc", "--retention-days", "1"])
        .env("CDAMUX_HOME", &home)
        .env("PATH", "/nonexistent")
        .output()
        .expect("spawn cdamux");
    assert!(
        !gc.status.success(),
        "gc without tmux should abort: {}",
        String::from_utf8_lossy(&gc.stderr)
    );
    let err = String::from_utf8_lossy(&gc.stderr);
    assert!(
        err.contains("cannot probe tmux") || err.contains("tmux"),
        "{err}"
    );
    assert!(
        path.exists(),
        "agent must remain when gc aborts on tmux failure"
    );
}

#[test]
fn kill_archive_keeps_record_and_events_readable_and_clean_worktree_refuses() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env_remove("CDAMUX_AGENT_ID")
            .env_remove("TMUX")
            .output()
            .expect("spawn cdamux")
    };
    let gone = tmp.path().join("gone");
    let doc = format!(
        r#"{{"id":"a-arch1","role":"worker","status":"done","name":"w","cwd":"{}"}}"#,
        gone.display()
    );
    assert!(run(&["state", "set", "agents", "a-arch1", &doc]).status.success());

    let before = run(&["events", "--agent", "a-arch1", "--archived"]);
    assert_eq!(before.status.code(), Some(1), "not archived yet");

    let kill = run(&["worker", "kill", "a-arch1", "--archive"]);
    assert!(kill.status.success(), "{}", String::from_utf8_lossy(&kill.stderr));
    assert!(!home.join("agents/a-arch1.json").exists());
    assert!(home.join("archive/agents/a-arch1.json").is_file());

    let ls = run(&["archive", "ls", "--json"]);
    let rows: serde_json::Value = serde_json::from_slice(&ls.stdout).unwrap();
    assert_eq!(rows[0]["id"], "a-arch1");
    let ev = run(&["events", "--agent", "a-arch1", "--archived", "--json"]);
    assert!(ev.status.success());
    let feed = String::from_utf8_lossy(&ev.stdout);
    for event in ["kill", "archive"] {
        assert!(feed.contains(&format!(r#""event":"{event}""#)), "{event} missing: {feed}");
    }
    assert!(feed.lines().all(|l| l.contains("a-arch1")), "{feed}");

    // The record is archived and the worktree path is gone: refused, one stderr line, JSON on stdout.
    let clean = run(&["worker", "clean", "a-arch1", "--worktree", "--json"]);
    assert_eq!(clean.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&clean.stderr).lines().count(), 1);
    let out: serde_json::Value = serde_json::from_slice(&clean.stdout).unwrap();
    assert_eq!((out["removed"].as_bool(), out["id"].as_str()), (Some(false), Some("a-arch1")));
}

#[test]
fn clean_worktree_refuses_unknown_unrecorded_and_foreign_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |caller: Option<&str>, args: &[&str]| {
        let mut c = Command::new(bin);
        c.args(args).env("CDAMUX_HOME", &home).env_remove("TMUX").env_remove("CDAMUX_AGENT_ID");
        if let Some(id) = caller {
            c.env("CDAMUX_AGENT_ID", id);
        }
        c.output().expect("spawn cdamux")
    };
    let set = |id: &str, doc: &str| {
        assert!(run(None, &["state", "set", "agents", id, doc]).status.success());
    };
    set("a-nocwd", r#"{"id":"a-nocwd","role":"worker","parent":"a-orch","status":"done"}"#);
    set("a-mine", r#"{"id":"a-mine","role":"worker","parent":"a-orch","status":"done","cwd":"/nonexistent"}"#);
    set("a-peer", r#"{"id":"a-peer","role":"orchestrator","parent":"a-orch","status":"done","cwd":"/nonexistent"}"#);

    let cases = [
        (None, "a-missing", "agent not found"),
        (None, "a-nocwd", "no worktree recorded"),
        (Some("a-other"), "a-mine", "not one of your workers"),
        (Some("a-orch"), "a-peer", "not one of your workers"),
        (Some("a-orch"), "a-mine", "does not exist"),
    ];
    for (caller, id, reason) in cases {
        let out = run(caller, &["worker", "clean", id, "--worktree"]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{id}: {err}");
        assert_eq!(err.lines().count(), 1, "{id}: {err}");
        assert!(err.contains(reason), "{id}: want '{reason}', got {err}");
    }
}

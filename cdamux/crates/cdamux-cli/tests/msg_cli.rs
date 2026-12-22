//! Binary smoke test for `cdamux msg send|read` under a temp CDAMUX_HOME.

use cdamux_core::hermetic::Command;

#[test]
fn msg_send_read_ack_and_ask_status() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");

    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("CDAMUX_AGENT_ID", "a-cli02")
            .output()
            .expect("spawn cdamux")
    };

    assert!(run(&[
        "state",
        "set",
        "agents",
        "a-cli01",
        r#"{"id":"a-cli01","client":"claude","host":"c-orch","role":"orchestrator","status":"working"}"#,
    ])
    .status
    .success());
    assert!(run(&[
        "state",
        "set",
        "agents",
        "a-cli02",
        r#"{"id":"a-cli02","client":"claude","host":"c-w","role":"worker","parent":"a-cli01"}"#,
    ])
    .status
    .success());

    let send = run(&[
        "msg",
        "send",
        "--to",
        "a-cli01",
        "--kind",
        "ask",
        "which schema?",
    ]);
    assert!(
        send.status.success(),
        "send: {}",
        String::from_utf8_lossy(&send.stderr)
    );
    let mid = String::from_utf8_lossy(&send.stdout);
    assert!(mid.trim().starts_with("m-"), "{mid}");

    let blocked = run(&["state", "get", "agents", "a-cli02"]);
    assert!(blocked.status.success());
    assert!(
        String::from_utf8_lossy(&blocked.stdout).contains("blocked"),
        "{}",
        String::from_utf8_lossy(&blocked.stdout)
    );

    // The asking worker cannot mark its own ask; a human (no agent id) can.
    let ask_id = mid.split_whitespace().next().unwrap();
    let own = run(&["msg", "escalated", ask_id]);
    assert_eq!(own.status.code(), Some(2), "{}", String::from_utf8_lossy(&own.stderr));
    let human = Command::new(bin)
        .args(["msg", "escalated", ask_id])
        .env("CDAMUX_HOME", &home)
        .env_remove("CDAMUX_AGENT_ID")
        .output()
        .unwrap();
    assert!(human.status.success(), "{}", String::from_utf8_lossy(&human.stderr));

    let read = run(&["msg", "read", "--agent", "a-cli01"]);
    assert!(read.status.success(), "{}", String::from_utf8_lossy(&read.stderr));
    let out = String::from_utf8_lossy(&read.stdout);
    assert!(out.contains("which schema?"), "{out}");
    assert!(out.contains("\"kind\":\"ask\""), "{out}");

    let ack = run(&["msg", "read", "--agent", "a-cli01", "--ack"]);
    assert!(ack.status.success());
    let empty = run(&["msg", "read", "--agent", "a-cli01"]);
    assert!(empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stdout).trim().is_empty());

    let answer = Command::new(bin)
        .args([
            "msg",
            "send",
            "--from",
            "a-cli01",
            "--to",
            "a-cli02",
            "--kind",
            "answer",
            "use v2",
        ])
        .env("CDAMUX_HOME", &home)
        .output()
        .unwrap();
    assert!(
        answer.status.success(),
        "{}",
        String::from_utf8_lossy(&answer.stderr)
    );
    let cleared = run(&["state", "get", "agents", "a-cli02"]);
    assert!(String::from_utf8_lossy(&cleared.stdout).contains("idle"));

    assert!(home.join("inbox/a-cli01.jsonl").is_file());
    assert!(home.join("inbox/a-cli01.cursor").is_file());
}

/// ADR-023 guard 6a: an identical unread repeat prints `refused`, exits non-zero and
/// leaves the inbox unchanged; the hook log names the refusal without the text.
#[test]
fn msg_send_refuses_an_identical_repeat() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("CDAMUX_AGENT_ID", "a-rp02")
            .output()
            .expect("spawn cdamux")
    };
    let rec = r#"{"id":"a-rp01","role":"orchestrator"}"#;
    assert!(run(&["state", "set", "agents", "a-rp01", rec]).status.success());
    let send = || run(&["msg", "send", "--to", "a-rp01", "--kind", "relay", "thanks!"]);

    assert!(send().status.success());
    let inbox = std::fs::read_to_string(home.join("inbox/a-rp01.jsonl")).unwrap();
    let again = send();
    assert_eq!(again.status.code(), Some(2), "{}", String::from_utf8_lossy(&again.stderr));
    assert_eq!(String::from_utf8_lossy(&again.stdout).trim(), "refused");
    assert!(String::from_utf8_lossy(&again.stderr).contains("refused: repeats unread m-"));
    assert_eq!(std::fs::read_to_string(home.join("inbox/a-rp01.jsonl")).unwrap(), inbox);
    let log = std::fs::read_to_string(home.join("logs/hooks.log")).unwrap();
    let refused = log.lines().find(|l| l.contains("\"decision\":\"refused\"")).expect(&log);
    assert!(refused.contains("\"agent\":\"a-rp01\"") && !refused.contains("thanks!"), "{refused}");
}

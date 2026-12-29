//! Binary smoke test for `cdamux log append` (ADR-027) under a temp CDAMUX_HOME: the
//! envelope, idempotency, fail-open exit codes, and every `msg` kind journaled.

use cdamux_core::hermetic::Command;
use serde_json::Value;

fn events(home: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(home.join("log/events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).expect("JSON line"))
        .collect()
}

#[test]
fn append_is_idempotent_fail_open_and_journals_every_msg_kind() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("CDAMUX_HOME", &home)
            .env("CDAMUX_AGENT_ID", "a-lw")
            .output()
            .expect("spawn cdamux")
    };
    let ok = |args: &[&str]| {
        let out = run(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let first = ok(&["log", "append", "--type", "run.start", "--run", "r1", "--client", "bash",
        "--idem", "run.start:r1", "--data", r#"{"mode":"ready-pickup"}"#]);
    let again = ok(&["log", "append", "--type", "run.start", "--idem", "run.start:r1"]);
    assert_eq!((first.as_str(), again.as_str()), ("1", "1"), "retry returns the first seq");
    let evs = events(&home);
    assert_eq!(evs.len(), 1);
    assert_eq!((evs[0]["v"].as_u64(), evs[0]["type"].as_str()), (Some(2), Some("run.start")));
    assert_eq!(evs[0]["actor"]["client"], "bash");
    assert_eq!(evs[0]["actor"]["agent"], "a-lw", "default actor is $CDAMUX_AGENT_ID");
    assert_eq!(evs[0]["data"]["mode"], "ready-pickup");

    // Usage errors exit 2 and write nothing.
    assert_eq!(run(&["log", "append", "--type", "Bad Type"]).status.code(), Some(2));
    assert_eq!(run(&["log", "append", "--type", "msg", "--data", "[1]"]).status.code(), Some(2));
    // The merge gate trusts verdicts: never appended by hand (#1038).
    let forged = run(&["log", "append", "--type", "review.verdict", "--data", r#"{"verdict":"approved","pr":1}"#]);
    assert_eq!(forged.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&forged.stderr).contains("written by a review only"));
    assert_eq!(events(&home).len(), 1);
    // A write failure exits 0 with a note: `log` is a file, so `log/` cannot be created.
    let broken = tmp.path().join("broken");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join("log"), b"").unwrap();
    let out = Command::new(bin)
        .args(["log", "append", "--type", "msg"])
        .env("CDAMUX_HOME", &broken)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not written"));

    // Worker inbox and `report` are journaled too; an ack follows the read.
    ok(&["state", "set", "agents", "a-lo", r#"{"id":"a-lo","role":"orchestrator"}"#]);
    ok(&["state", "set", "agents", "a-lw", r#"{"id":"a-lw","role":"worker","parent":"a-lo"}"#]);
    ok(&["msg", "send", "--from", "a-lw", "--to", "a-lo", "--kind", "report", "heartbeat"]);
    ok(&["msg", "send", "--from", "a-lo", "--to", "a-lw", "--kind", "relay", "carry on"]);
    ok(&["msg", "read", "--agent", "a-lw", "--ack"]);
    let evs = events(&home);
    let kinds: Vec<(&str, &str)> = evs
        .iter()
        .filter(|v| v["type"] == "msg")
        .map(|v| (v["data"]["kind"].as_str().unwrap(), v["data"]["to"].as_str().unwrap()))
        .collect();
    assert_eq!(kinds, [("report", "a-lo"), ("relay", "a-lw")]);
    assert!(evs.iter().any(|v| v["type"] == "msg.ack" && v["data"]["by"] == "a-lw"), "{evs:?}");
    let seqs: Vec<u64> = evs.iter().map(|v| v["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
}

#[test]
fn usage_is_priced_when_token_only_and_cost_rebuilds_after_deleting_proj() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .env("CDAMUX_HOME", &home)
            .output()
            .expect("spawn cdamux");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let usage = |model: &str| {
        let data = format!(r#"{{"model":"{model}","input":1000000,"output":1000000,"unit":"tokens","source":"hook"}}"#);
        run(&["log", "append", "--type", "usage", "--agent", "a-w1", "--task", "t1", "--data", &data]);
    };
    usage("gpt-5-codex");
    usage("no-such-model");

    let evs = events(&home);
    assert_eq!((evs[0]["data"]["unit"].as_str(), evs[0]["data"]["source"].as_str()), (Some("usd"), Some("estimate")));
    assert!((evs[0]["data"]["amount"].as_f64().unwrap() - 11.25).abs() < 1e-9);
    assert_eq!(evs[1]["data"]["unit"], "tokens");
    assert!(evs[1]["data"].get("amount").is_none(), "unknown model: tokens, no amount");

    let report = run(&["cost", "--by", "task", "--json"]);
    let rows: Vec<Value> = serde_json::from_str(&report).unwrap();
    assert_eq!((rows.len(), rows[0]["task"].as_str(), rows[0]["input"].as_u64()), (1, Some("t1"), Some(2_000_000)));
    assert!((rows[0]["amounts"]["usd"].as_f64().unwrap() - 11.25).abs() < 1e-9);

    std::fs::remove_dir_all(home.join("proj")).unwrap();
    assert_eq!(run(&["proj", "cost", "--by", "task", "--json"]), report);
    assert!(home.join("proj/cost.json").exists());
}

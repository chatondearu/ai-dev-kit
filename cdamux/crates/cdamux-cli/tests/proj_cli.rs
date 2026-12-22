//! Binary smoke test for `cdamux proj` (snapshot + cache writers) and `cdamux events --v1`
//! (ADR-027) under a temp CDAMUX_HOME.

use cdamux_core::hermetic::Command;
use serde_json::Value;

#[test]
fn proj_rebuilds_the_caches_and_events_v1_reads_the_log() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = env!("CARGO_BIN_EXE_cdamux");
    let ok = |args: &[&str]| {
        let out = Command::new(bin).args(args).env("CDAMUX_HOME", &home).env_remove("CDAMUX_AGENT_ID").output().expect("spawn cdamux");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let append = |kind: &str, data: &str| ok(&["log", "append", "--type", kind, "--client", "cdamux", "--data", data]);
    append("agent.spawn", r#"{"agent":"a-orch1","role":"orchestrator","host":"claude"}"#);
    append("msg", r#"{"id":"m-1","from":"a-w1","to":"a-orch1","kind":"ask","text":"which db?"}"#);
    append("task.create", r#"{"id":"t1"}"#);

    assert_eq!(ok(&["proj"]), "folded to seq 3; 3 cache file(s) written");
    let snap: Value = serde_json::from_str(&std::fs::read_to_string(home.join("proj/snapshot.json")).unwrap()).unwrap();
    assert_eq!(snap["cursor"], 3);
    assert!(std::fs::read_to_string(home.join("agents/a-orch1.json")).unwrap().contains("\"orchestrator\""));
    assert_eq!(
        std::fs::read_to_string(home.join("inbox/a-orch1.jsonl")).unwrap(),
        format!("{{\"from\":\"a-w1\",\"id\":\"m-1\",\"kind\":\"ask\",\"text\":\"which db?\",\"to\":\"a-orch1\",\"ts\":{}}}\n", ts_of_msg(&home))
    );
    assert_eq!(ok(&["proj"]), "folded to seq 3; 0 cache file(s) written", "existing caches are left alone");

    // v1 view: the orchestrator's spawn and the ask; task.create has no v1 shape.
    let v1: Vec<Value> = ok(&["events", "--v1", "--json"]).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let shape: Vec<(&str, &str)> = v1.iter().map(|v| (v["cursor"].as_str().unwrap(), v["type"].as_str().unwrap())).collect();
    assert_eq!(shape, [("1", "lifecycle"), ("2", "msg")]);
    assert_eq!(v1[1]["text"], "which db?");
    assert_eq!(ok(&["events", "--v1", "--json", "--since", "2"]), "");
    let refused = Command::new(bin).args(["events", "--v1", "--since", "9"]).env("CDAMUX_HOME", &home).output().unwrap();
    assert_eq!(refused.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&refused.stderr).starts_with("events: cursor refused: "));
}

/// Second the message event was written (the inbox line carries it, `ts` of the event / 1000).
fn ts_of_msg(home: &std::path::Path) -> u64 {
    std::fs::read_to_string(home.join("log/events.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["type"] == "msg")
        .map(|v| v["ts"].as_u64().unwrap() / 1000)
        .unwrap()
}

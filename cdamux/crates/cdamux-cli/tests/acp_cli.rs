//! Binary test for `cdamux acp run` (ADR-030): a fake ACP CLI (a shell script) behind the
//! bridge. The first prompt file and each stdin line (a wake line) are one `session/prompt`
//! turn; the log gets `usage`, `agent.turn` per turn and one `agent.exit` at the end.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::io::Write;
use std::process::Stdio;

/// Answers `initialize`, `session/new` and `session/prompt` (one text chunk, a usage update,
/// `end_turn`); each prompt's text is appended to `$PROMPTS`.
const FAKE_ACP: &str = r#"
while IFS= read -r line; do
  id=${line#*\"id\":}; id=${id%%,*}
  case "$line" in
    *'"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"loadSession\":true}}}" ;;
    *'"session/new"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s1\"}}" ;;
    *'"session/prompt"'*)
      echo "$line" >> "$PROMPTS"
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done-it"}}}}'
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"usage_update","used":42,"size":100}}}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
  esac
done
"#;

#[test]
fn a_wake_line_becomes_a_prompt_turn_with_usage_and_exit_events() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, prompts) = (tmp.path().join("home"), tmp.path().join("prompts"));
    let first = tmp.path().join("first.md");
    std::fs::write(&first, "the task").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_cdamux"))
        .args(["acp", "run", "--prompt-file"])
        .arg(&first)
        .args(["--", "sh", "-c", FAKE_ACP])
        .current_dir(tmp.path())
        .env("CDAMUX_HOME", &home)
        .env("CDAMUX_AGENT_ID", "a-acp1")
        .env("PROMPTS", &prompts)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"you have a message\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "exit {:?}", out.status.code());

    let transcript = String::from_utf8_lossy(&out.stdout);
    assert!(transcript.contains("[acp] session s1 ready") && transcript.contains("done-it"), "{transcript}");
    let sent = std::fs::read_to_string(&prompts).unwrap();
    assert_eq!(sent.lines().count(), 2, "{sent}");
    assert!(sent.contains("the task") && sent.contains("you have a message"), "{sent}");

    let log = std::fs::read_to_string(home.join("log/events.jsonl")).unwrap();
    let events: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["usage", "agent.turn", "usage", "agent.turn", "agent.exit"]);
    assert!(events.iter().all(|e| e["actor"]["agent"] == "a-acp1" && e["actor"]["client"] == "acp"));
    assert_eq!(events[0]["data"]["input"], 42);
    assert_eq!(events[4]["data"]["class"], "done");
}

#[test]
fn a_missing_command_is_a_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_cdamux")).args(["acp", "run"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

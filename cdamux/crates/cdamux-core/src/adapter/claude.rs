//! Claude Code: pre-assigned `--session-id`, positional first prompt, `stream-json` parser.

use super::stream::Parsed;
use super::{words, AgentAdapter, BoundaryReq, Caps, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use serde_json::{json, Value};
use std::path::Path;

pub struct Claude;

/// Characters of assistant text kept on an `agent.turn` (the log caps an event at 16 KiB).
const TEXT_MAX: usize = 3000;

impl AgentAdapter for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.claude.as_ref()
    }
    fn capabilities(&self) -> Caps {
        Caps { preassigned_session_id: true, own_branch_rules: true, reports_needs_input: true, ..Caps::default() }
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::claude_sandbox(req)
    }
    fn session_id_arg(&self, id: &str) -> Option<String> {
        Some(format!("--session-id {id}"))
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume {id}"))
    }
    /// `-p` reads the prompt on stdin; `dontAsk` and the settings come from the boundary.
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::stdin(words(&[command, "-p", flags]), prompt_file)
    }
    /// `stream-json` in print mode needs `--verbose`.
    fn print_stream_args(&self) -> Option<&'static str> {
        Some("--output-format stream-json --verbose")
    }
    fn parse(&self, line: &str) -> Vec<Parsed> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        match (v["type"].as_str(), v["subtype"].as_str()) {
            (Some("system"), Some("init")) => vec![Parsed::new(
                "agent.turn",
                "init",
                json!({"phase": "start", "session_id": v["session_id"], "model": v["model"]}),
            )],
            (Some("assistant"), _) => assistant(&v),
            (Some("result"), _) => result(&v),
            _ => Vec::new(),
        }
    }
}

/// `agent.turn` for the text of a message, one `tool.call` per `tool_use` block.
fn assistant(v: &Value) -> Vec<Parsed> {
    let msg = &v["message"];
    let blocks = msg["content"].as_array().map(Vec::as_slice).unwrap_or_default();
    let text: String = blocks.iter().filter_map(|b| (b["type"] == "text").then(|| b["text"].as_str()).flatten()).collect();
    let mut out = Vec::new();
    if !text.is_empty() {
        let truncated = text.chars().count() > TEXT_MAX;
        let text: String = text.chars().take(TEXT_MAX).collect();
        out.push(Parsed::new(
            "agent.turn",
            "text",
            json!({"phase": "end", "turn_id": msg["id"], "text": text, "truncated": truncated}),
        ));
    }
    for b in blocks.iter().filter(|b| b["type"] == "tool_use") {
        let id = b["id"].as_str().unwrap_or_default();
        out.push(Parsed::new(
            "tool.call",
            format!("tool:{id}"),
            json!({"tool": b["name"], "tool_use_id": b["id"], "decision": "allow"}),
        ));
    }
    out
}

/// Denied tool calls, one `usage` when the result has a usage block, then `agent.exit`.
fn result(v: &Value) -> Vec<Parsed> {
    let mut out = Vec::new();
    for (i, d) in v["permission_denials"].as_array().map(Vec::as_slice).unwrap_or_default().iter().enumerate() {
        out.push(Parsed::new(
            "tool.call",
            format!("deny:{i}"),
            json!({"tool": d["tool_name"], "tool_use_id": d["tool_use_id"], "decision": "deny"}),
        ));
    }
    if let Some(u) = usage(v) {
        out.push(Parsed::new("usage", "usage", u));
    }
    let subtype = v["subtype"].as_str().unwrap_or("unknown");
    out.push(Parsed::new(
        "agent.exit",
        "exit",
        json!({
            "class": exit_class(subtype, v["is_error"].as_bool().unwrap_or(false)),
            "subtype": subtype,
            "num_turns": v["num_turns"],
            "duration_ms": v["duration_ms"],
        }),
    ));
    out
}

/// ADR-024 classes: a run that ended by itself is `ok`; out of turns is a `quality` miss;
/// anything else is `infra`.
fn exit_class(subtype: &str, is_error: bool) -> &'static str {
    match subtype {
        "success" if !is_error => "ok",
        "error_max_turns" => "quality",
        _ => "infra",
    }
}

/// `usage` data of a `result`: USD from `total_cost_usd` when present, else tokens. `None`
/// without a `usage` block.
fn usage(v: &Value) -> Option<Value> {
    let u = v.get("usage").filter(|u| u.is_object())?;
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    // `modelUsage` also lists the helper models: the one that wrote the most is the run's.
    let model = v["modelUsage"]
        .as_object()
        .and_then(|m| m.iter().max_by_key(|(_, u)| u["outputTokens"].as_u64()).map(|(k, _)| k.clone()));
    let mut d = json!({
        "input": n("input_tokens") + n("cache_creation_input_tokens"),
        "cached": n("cache_read_input_tokens"),
        "output": n("output_tokens"),
        "unit": "tokens",
        "source": "result",
    });
    if let Some(m) = model {
        d["model"] = json!(m);
    }
    if let Some(cost) = v["total_cost_usd"].as_f64() {
        d["unit"] = json!("usd");
        d["amount"] = json!(cost);
    }
    Some(d)
}

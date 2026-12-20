//! Factory `droid`: `exec -o stream-json` print mode, `-s <id>` resume, credit usage.
//!
//! Autonomy comes from the tier rows (`--auto low|medium|high`); `-w` is never typed because
//! cdamux owns the worktree. Hooks are the Claude ones (same hook names and stdin fields).

use super::stream::Parsed;
use super::{AgentAdapter, BoundaryReq};
use crate::{AgentEntry, AgentsConfig};
use serde_json::{json, Value};

pub struct Factory;

/// Characters of assistant text kept on an `agent.turn` (the log caps an event at 16 KiB).
const TEXT_MAX: usize = 3000;

impl AgentAdapter for Factory {
    fn name(&self) -> &'static str {
        "factory"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.factory.as_ref()
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::factory_sandbox(req)
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(format!("exec -o stream-json {file_arg}"))
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} -s {id}"))
    }
    fn parse(&self, line: &str) -> Vec<Parsed> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        match v["type"].as_str() {
            Some("system") => vec![Parsed::new(
                "agent.turn",
                "init",
                json!({"phase": "start", "session_id": v["session_id"], "model": v["model"]}),
            )],
            Some("message") if v["role"] == "assistant" => message(&v),
            Some("tool_call") => {
                let id = v["id"].as_str().unwrap_or_default();
                vec![Parsed::new(
                    "tool.call",
                    format!("tool:{id}"),
                    json!({"tool": v["toolName"], "tool_use_id": v["id"], "decision": "allow"}),
                )]
            }
            Some("tool_result") if v["isError"].as_bool().unwrap_or(false) => {
                let id = v["id"].as_str().unwrap_or_default();
                vec![Parsed::new(
                    "tool.call",
                    format!("result:{id}"),
                    json!({"tool": v["toolId"], "tool_use_id": v["id"], "decision": "error"}),
                )]
            }
            Some("completion") => completion(&v),
            _ => Vec::new(),
        }
    }
}

/// `agent.turn` for the text of an assistant message.
fn message(v: &Value) -> Vec<Parsed> {
    let text = v["text"].as_str().unwrap_or_default();
    if text.is_empty() {
        return Vec::new();
    }
    let truncated = text.chars().count() > TEXT_MAX;
    let text: String = text.chars().take(TEXT_MAX).collect();
    vec![Parsed::new("agent.turn", "text", json!({"phase": "end", "turn_id": v["id"], "text": text, "truncated": truncated}))]
}

/// One `usage` when the completion reports credits, then `agent.exit`.
fn completion(v: &Value) -> Vec<Parsed> {
    let mut out = Vec::new();
    if let Some(u) = usage(v) {
        out.push(Parsed::new("usage", "usage", u));
    }
    out.push(Parsed::new(
        "agent.exit",
        "exit",
        json!({"class": "ok", "num_turns": v["numTurns"], "duration_ms": v["durationMs"]}),
    ));
    out
}

/// `usage` data of a completion: `usage.factory_credits` as `credits` (also under `result`),
/// with the token counts when present. `None` without credits.
fn usage(v: &Value) -> Option<Value> {
    let u = [&v["usage"], &v["result"]["usage"]].into_iter().find(|u| u["factory_credits"].is_number())?;
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Some(json!({
        "input": n("input_tokens"),
        "cached": n("cache_read_input_tokens"),
        "output": n("output_tokens"),
        "unit": "credits",
        "amount": u["factory_credits"],
        "source": "result",
    }))
}

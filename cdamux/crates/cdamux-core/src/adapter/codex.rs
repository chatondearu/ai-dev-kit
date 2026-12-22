//! Codex: positional first prompt, `-m` model option, `resume <id>` subcommand, and the
//! `codex exec --json` stream parser.

use super::stream::Parsed;
use super::{words, AgentAdapter, BoundaryReq, Caps, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use serde_json::{json, Value};
use std::path::Path;

pub struct Codex;

/// Characters of assistant text kept on an `agent.turn` (the log caps an event at 16 KiB).
const TEXT_MAX: usize = 3000;

/// The stream names no model, so its tokens are priced as this row of `prices.tsv`.
const PRICED_MODEL: &str = "gpt-5-codex";

impl AgentAdapter for Codex {
    fn name(&self) -> &'static str {
        "codex"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.codex.as_ref()
    }
    fn capabilities(&self) -> Caps {
        Caps { own_branch_rules: true, reports_needs_input: true, ..Caps::default() }
    }
    fn detect(&self, command: &str) -> Option<String> {
        crate::worker::codex_version_refusal(command)
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::codex_sandbox(req)
    }
    fn model_opt(&self) -> &'static str {
        "-m"
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(file_arg.to_string())
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} resume {id}"))
    }
    ///`exec -` reads the prompt on stdin; writes stay in the worktree.
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::stdin(words(&[command, "exec --sandbox workspace-write", flags, "-"]), prompt_file)
    }
    fn print_stream_args(&self) -> Option<&'static str> {
        Some("--json")
    }
    fn parse(&self, line: &str) -> Vec<Parsed> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        match v["type"].as_str() {
            Some("thread.started") => {
                vec![Parsed::new("agent.turn", "init", json!({"phase": "start", "session_id": v["thread_id"]}))]
            }
            Some("item.completed") => item(&v["item"]),
            Some("turn.completed") => completed(&v),
            Some("turn.failed") => vec![exit("infra", v["error"]["message"].clone())],
            _ => Vec::new(),
        }
    }
}

/// `agent.turn` for a message, `tool.call` for a tool item; reasoning, plans and unknown
/// item types give nothing.
fn item(it: &Value) -> Vec<Parsed> {
    let id = it["id"].as_str().unwrap_or_default();
    let tool = match it["type"].as_str() {
        Some("agent_message") => {
            let text = it["text"].as_str().unwrap_or_default();
            if text.is_empty() {
                return Vec::new();
            }
            let truncated = text.chars().count() > TEXT_MAX;
            let cut: String = text.chars().take(TEXT_MAX).collect();
            let data = json!({"phase": "end", "turn_id": id, "text": cut, "truncated": truncated});
            return vec![Parsed::new("agent.turn", "text", data).with_full(text)];
        }
        Some("command_execution") => "shell".to_string(),
        Some("file_change") => "apply_patch".to_string(),
        Some("web_search") => "web_search".to_string(),
        Some("mcp_tool_call") => format!("mcp:{}.{}", it["server"].as_str().unwrap_or("?"), it["tool"].as_str().unwrap_or("?")),
        _ => return Vec::new(),
    };
    vec![Parsed::new("tool.call", format!("tool:{id}"), json!({"tool": tool, "tool_use_id": id, "decision": "allow"}))]
}

/// One `usage` (tokens only: `log::append` prices it) then the clean `agent.exit`. Codex
/// counts cached tokens inside `input_tokens`; `usage.input` is the uncached part.
fn completed(v: &Value) -> Vec<Parsed> {
    let mut out = Vec::new();
    if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
        let n = |k: &str| u[k].as_u64().unwrap_or(0);
        let cached = n("cached_input_tokens");
        out.push(Parsed::new(
            "usage",
            "usage",
            json!({
                "model": PRICED_MODEL,
                "input": n("input_tokens").saturating_sub(cached),
                "cached": cached,
                "output": n("output_tokens"),
                "unit": "tokens",
                "source": "result",
            }),
        ));
    }
    out.push(exit("ok", Value::Null));
    out
}

/// ADR-024 classes: a turn that completed is `ok`; a failed one is `infra`.
fn exit(class: &'static str, error: Value) -> Parsed {
    Parsed::new("agent.exit", "exit", json!({"class": class, "error": error}))
}

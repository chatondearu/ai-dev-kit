//! Factory `droid`: `exec -o stream-json` print mode, `-s <id>` resume, credit usage.
//!
//! Autonomy, model and effort come from the tier rows (`--auto`, `-m`, `--reasoning-effort`);
//! `-w` is never typed because cdamux owns the worktree. Hooks are the Claude ones (same hook names and stdin fields).

use super::stream::Parsed;
use super::{file_arg, words, AgentAdapter, BoundaryReq, Caps, PrintCmd, SpawnSpec};
use crate::{AgentEntry, AgentsConfig};
use serde_json::{json, Value};
use std::path::Path;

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
    fn capabilities(&self) -> Caps {
        // No `stream`: without a prompt file the pane is the interactive TUI, with no hooks.
        Caps::default()
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::factory_sandbox(req)
    }
    /// The tier flags belong to `exec`: those the caller already put after the executable move
    /// behind it (`droid exec -o stream-json --auto low "<prompt>"`). The interactive TUI
    /// keeps `--auto` only: there `-r` means `--resume`, and no model option is documented.
    fn spawn(&self, spec: &SpawnSpec<'_>) -> String {
        let (rest, auto, model) = split_exec(spec.command);
        let Some(file) = spec.prompt_file else { return words(&[&rest, &auto]) };
        words(&[&rest, "exec -o stream-json", &auto, &model, &file_arg(file)])
    }
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::arg(words(&[command, "exec -o stream-json", flags, &file_arg(prompt_file)]))
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        let (rest, auto, _) = split_exec(command);
        Some(format!("{} -s {id}", words(&[&rest, &auto])))
    }
    /// `print_cmd` already streams.
    fn print_stream_args(&self) -> Option<&'static str> {
        Some("")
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

/// `command` without its `exec` tier options, then `--auto`, then the model and effort ones.
fn split_exec(command: &str) -> (String, String, String) {
    let (mut rest, mut auto, mut model) = (Vec::new(), Vec::new(), Vec::new());
    let mut it = command.split_whitespace();
    while let Some(w) = it.next() {
        let into = match w.split('=').next() {
            Some("--auto") => &mut auto,
            Some("-m" | "--model" | "--reasoning-effort") => &mut model,
            _ => {
                rest.push(w);
                continue;
            }
        };
        into.push(w);
        if !w.contains('=') {
            into.extend(it.next());
        }
    }
    (rest.join(" "), auto.join(" "), model.join(" "))
}

/// `agent.turn` for the text of an assistant message.
fn message(v: &Value) -> Vec<Parsed> {
    let text = v["text"].as_str().unwrap_or_default();
    if text.is_empty() {
        return Vec::new();
    }
    let truncated = text.chars().count() > TEXT_MAX;
    let cut: String = text.chars().take(TEXT_MAX).collect();
    let data = json!({"phase": "end", "turn_id": v["id"], "text": cut, "truncated": truncated});
    vec![Parsed::new("agent.turn", "text", data).with_full(text)]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `--auto` is an `exec` option: tier flags typed after the executable land behind `exec`.
    #[test]
    fn tier_flags_follow_exec() {
        let spec = SpawnSpec { command: "droid --auto low --foo", prompt_file: Some(Path::new("/p")), session_id: None };
        assert_eq!(Factory.spawn(&spec), "droid --foo exec -o stream-json --auto low \"$(cat /p)\"");
        assert_eq!(split_exec("droid --auto=high"), ("droid".into(), "--auto=high".into(), String::new()));
        // Model and effort go behind `exec`, and never reach the TUI or a resume.
        let command = "droid --auto low -m x --reasoning-effort low";
        let exec = SpawnSpec { command, ..spec };
        assert_eq!(Factory.spawn(&exec), "droid exec -o stream-json --auto low -m x --reasoning-effort low \"$(cat /p)\"");
        assert_eq!(Factory.spawn(&SpawnSpec { command, ..Default::default() }), "droid --auto low");
        assert_eq!(Factory.resume(command, "i1").unwrap(), "droid --auto low -s i1");
    }
}

//! Gemini CLI (`gemini`): `-i` first prompt, `--resume` resume, `stream-json` print mode,
//! first-party hooks and `--sandbox` stacked inside the cdamux sandbox (ADR-028, ADR-030).
//! ACP stays the fallback for a Gemini CLI too old for these.

use super::stream::Parsed;
use super::{file_arg, words, AgentAdapter, BoundaryReq, PrintCmd};
use crate::{AgentEntry, AgentsConfig};
use serde_json::{json, Value};
use std::path::Path;

pub struct Gemini;

/// Characters of assistant text kept on an `agent.turn` (the log caps an event at 16 KiB).
const TEXT_MAX: usize = 3000;

/// Hook events cdamux subscribes to (`settings.json` → `hooks`).
#[allow(dead_code)] // rendered and tested; written into Gemini's settings after the live check (#741)
const HOOK_EVENTS: [&str; 4] = ["SessionStart", "BeforeTool", "AfterTool", "SessionEnd"];

impl AgentAdapter for Gemini {
    fn name(&self) -> &'static str {
        "gemini"
    }
    fn config<'a>(&self, agents: &'a AgentsConfig) -> Option<&'a AgentEntry> {
        agents.gemini.as_ref()
    }
    fn prompt_arg(&self, file_arg: &str) -> Option<String> {
        Some(format!("-i {file_arg}"))
    }
    fn resume(&self, command: &str, id: &str) -> Option<String> {
        Some(format!("{command} --resume {id}"))
    }
    fn sandbox(&self, req: &BoundaryReq<'_>) -> Option<String> {
        crate::worker::gemini_sandbox(req)
    }
    /// Headless: `-p` takes the prompt, `--output-format stream-json` the line stream.
    fn print_cmd(&self, command: &str, flags: &str, prompt_file: &Path) -> PrintCmd {
        PrintCmd::arg(words(&[command, "-p", &file_arg(prompt_file), "--output-format stream-json", flags]))
    }
    fn print_stream_args(&self) -> Option<&'static str> {
        Some("")
    }
    fn parse(&self, line: &str) -> Vec<Parsed> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        match v["type"].as_str() {
            Some("init") => vec![Parsed::new(
                "agent.turn",
                "init",
                json!({"phase": "start", "session_id": v["session_id"], "model": v["model"]}),
            )],
            Some("message") if v["role"] == "assistant" => message(&v),
            Some("tool_use") => vec![Parsed::new(
                "tool.call",
                format!("tool:{}", v["tool_id"].as_str().unwrap_or_default()),
                json!({"tool": v["tool_name"], "tool_use_id": v["tool_id"], "decision": "allow"}),
            )],
            Some("tool_result") => tool_result(&v),
            Some("result") => result(&v),
            _ => Vec::new(),
        }
    }
    fn hook(&self, payload: &str) -> Vec<Parsed> {
        let Ok(v) = serde_json::from_str::<Value>(payload) else { return Vec::new() };
        // The broker's verdict rides in `decision` (Gemini's own hook reply field); no verdict, allow.
        let decision = v["decision"].as_str().filter(|d| matches!(*d, "allow" | "deny" | "ask")).unwrap_or("allow");
        match v["hook_event_name"].as_str() {
            Some("SessionStart") => vec![status("working", &v["source"])],
            Some("SessionEnd") => vec![status("idle", &v["reason"])],
            Some(ev @ ("BeforeTool" | "AfterTool")) => {
                let id = v["tool_use_id"].as_str().unwrap_or_default();
                let phase = if ev == "BeforeTool" { "before" } else { "after" };
                vec![Parsed::new(
                    "tool.call",
                    format!("hook:{phase}:{id}"),
                    json!({"tool": v["tool_name"], "tool_use_id": v["tool_use_id"], "decision": decision, "phase": phase}),
                )]
            }
            _ => Vec::new(),
        }
    }
}

fn status(state: &str, why: &Value) -> Parsed {
    Parsed::new("agent.status", format!("status:{state}"), json!({"status": state, "reason": why}))
}

/// `agent.turn` for an assistant message.
fn message(v: &Value) -> Vec<Parsed> {
    let text = v["content"].as_str().unwrap_or_default();
    if text.is_empty() {
        return Vec::new();
    }
    let truncated = text.chars().count() > TEXT_MAX;
    let cut: String = text.chars().take(TEXT_MAX).collect();
    vec![Parsed::new("agent.turn", "text", json!({"phase": "end", "text": cut, "truncated": truncated})).with_full(text)]
}

/// The outcome of one tool run (`phase: result`), without a decision of its own.
fn tool_result(v: &Value) -> Vec<Parsed> {
    let id = v["tool_id"].as_str().unwrap_or_default();
    vec![Parsed::new(
        "tool.call",
        format!("result:{id}"),
        json!({"tool_use_id": v["tool_id"], "phase": "result", "status": v["status"]}),
    )]
}

/// One `usage`, then `agent.exit`.
fn result(v: &Value) -> Vec<Parsed> {
    let mut out = Vec::new();
    if let Some(u) = usage(&v["stats"]) {
        out.push(Parsed::new("usage", "usage", u));
    }
    let status = v["status"].as_str().unwrap_or("unknown");
    out.push(Parsed::new(
        "agent.exit",
        "exit",
        json!({
            "class": if status == "success" { "ok" } else { "infra" },
            "status": status,
            "duration_ms": v["stats"]["duration_ms"],
            "tool_calls": v["stats"]["tool_calls"],
        }),
    ));
    out
}

/// Tokens of a `result`'s `stats` (Gemini reports no money): `input_tokens` counts the cached
/// ones, so `input` is the rest. The log's price table turns it into an estimate when the
/// model is known. `None` without token counts.
fn usage(stats: &Value) -> Option<Value> {
    let n = |k: &str| stats[k].as_u64();
    let (total_in, output) = (n("input_tokens")?, n("output_tokens").unwrap_or(0));
    let cached = n("cached").unwrap_or(0).min(total_in);
    let mut d = json!({
        "input": total_in - cached,
        "cached": cached,
        "output": output,
        "unit": "tokens",
        "source": "result",
    });
    if let Some(m) = stats["models"].as_object().and_then(|m| m.keys().next()) {
        d["model"] = json!(m);
    }
    Some(d)
}

/// `hooks` block of a Gemini `settings.json`: every [`HOOK_EVENTS`] runs `<cda_hook> <event>`.
#[allow(dead_code)] // as HOOK_EVENTS
fn hooks_settings(cda_hook: &str) -> Value {
    let hooks: serde_json::Map<String, Value> = HOOK_EVENTS
        .iter()
        .map(|ev| {
            let entry = json!([{"matcher": "*", "hooks": [{"type": "command", "command": format!("{cda_hook} {ev}")}]}]);
            (ev.to_string(), entry)
        })
        .collect();
    json!({ "hooks": hooks })
}

/// Inner sandbox of `mode` (`seatbelt|docker|podman`): the flag typed after the command and the
/// `GEMINI_SANDBOX` value that picks the backend. `None` for another mode.
pub(crate) fn native_sandbox(mode: &str) -> Option<(String, &'static str)> {
    let backend = match mode {
        "seatbelt" => "sandbox-exec",
        "docker" => "docker",
        "podman" => "podman",
        _ => return None,
    };
    Some((format!(" {}", crate::client_sandbox::gemini_flags()), backend))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacked_sandbox_flag_and_backend_per_mode() {
        for (mode, backend) in [("docker", "docker"), ("seatbelt", "sandbox-exec"), ("podman", "podman")] {
            assert_eq!(native_sandbox(mode), Some((" --sandbox".to_string(), backend)));
        }
        assert_eq!(native_sandbox("none"), None);
    }

    #[test]
    fn spawn_resume_and_print_commands() {
        let a = Gemini;
        let file = Path::new("/p/a.md");
        assert_eq!(a.resume("gemini", "s1").as_deref(), Some("gemini --resume s1"));
        assert_eq!(
            a.print_cmd("gemini", "-m gemini-2.5-pro", file).command,
            "gemini -p \"$(cat /p/a.md)\" --output-format stream-json -m gemini-2.5-pro"
        );
    }

    #[test]
    fn hooks_settings_subscribe_the_four_events() {
        let s = hooks_settings("/bin/cda-hook");
        for ev in HOOK_EVENTS {
            assert_eq!(s["hooks"][ev][0]["hooks"][0]["command"], format!("/bin/cda-hook {ev}"));
        }
        assert_eq!(s["hooks"].as_object().unwrap().len(), 4);
    }
}

//! `cda-hook subagent <claude|cursor|opencode>`: sub-agent start / stop lines in the ledger of
//! the tmux session the CLI runs in (schema: cdamux/docs/subagents.md; was
//! `hooks/{claude,cursor,opencode}-subagent.js`). Fail-open: always exit 0, local only.

use crate::{js, ledger};
use serde_json::{json, Map, Value};

/// `v || undefined`: the value when truthy, else left out of the line.
fn opt(v: &Value) -> Value {
    if js::truthy(v) {
        v.clone()
    } else {
        Value::Null
    }
}

/// `path.dirname` of a path as given (relative ones stay relative).
fn dirname(p: &str) -> &str {
    match p.trim_end_matches('/').rfind('/') {
        Some(0) => "/",
        Some(i) => &p[..i],
        None => ".",
    }
}

fn join(dir: &str, rest: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{rest}")
    } else {
        format!("{dir}/{rest}")
    }
}

/// Claude Code SubagentStart / SubagentStop.
fn claude(input: &Value) {
    let event = match input["hook_event_name"].as_str() {
        Some("SubagentStart") => "start",
        Some("SubagentStop") => "stop",
        _ => return,
    };
    // Empty agent_type = Claude's internal agents (prompt suggestions, /btw): not sub-agents.
    if !js::truthy(&input["agent_id"]) || !js::truthy(&input["agent_type"]) {
        return;
    }
    // Docs show agent_id both with and without the `agent-` prefix; the transcript file is
    // always subagents/agent-<id>.jsonl. Normalize so start and stop share one id.
    let raw = js::string(&input["agent_id"]);
    let id = raw.strip_prefix("agent-").unwrap_or(&raw).to_string();
    let mut transcript = ledger::expand_home(&input["agent_transcript_path"]);
    if transcript.is_none() && js::truthy(&input["session_id"]) {
        // SubagentStart has no agent_transcript_path: derive it next to the main transcript.
        if let Some(main) = ledger::expand_home(&input["transcript_path"]) {
            let rest = format!("{}/subagents/agent-{id}.jsonl", js::string(&input["session_id"]));
            transcript = Some(join(dirname(&main), &rest));
        }
    }
    ledger::append(&[
        ("cli", json!("claude")),
        ("event", json!(event)),
        ("id", json!(id)),
        ("parent_id", opt(&input["session_id"])),
        ("name", json!(js::string(&input["agent_type"]))),
        ("transcript", json!(transcript)),
    ]);
}

/// Cursor subagentStart / subagentStop; answers `allow` on any error (subagentStart is a
/// permission hook: empty or invalid output would block the sub-agent).
fn cursor(input: Option<&Value>) {
    let name = input.and_then(|i| i["hook_event_name"].as_str()).unwrap_or("").to_string();
    if let Some(input) = input {
        cursor_line(input, &name);
    }
    ledger::print_line(if name == "subagentStop" { "{}" } else { r#"{"permission":"allow"}"# });
}

fn cursor_line(input: &Value, name: &str) {
    let event = match name {
        "subagentStart" => "start",
        "subagentStop" => "stop",
        _ => return,
    };
    // subagentStart carries subagent_id but no transcript; subagentStop carries the
    // transcript but no id. Cursor names the file subagents/<subagent_id>.jsonl, next to the
    // parent transcript, so the file name is the id that links the two lines.
    let mut transcript = ledger::expand_home(&input["agent_transcript_path"]);
    if transcript.is_none() && js::truthy(&input["subagent_id"]) {
        if let Some(main) = ledger::expand_home(&input["transcript_path"]) {
            transcript = Some(join(dirname(&main), &format!("subagents/{}.jsonl", js::string(&input["subagent_id"]))));
        }
    }
    let id = if event == "start" {
        opt(&input["subagent_id"])
    } else {
        transcript.as_deref().map_or(Value::Null, |t| {
            let base = ledger::basename(t);
            json!(base.strip_suffix(".jsonl").filter(|b| !b.is_empty()).unwrap_or(base))
        })
    };
    if !js::truthy(&id) {
        return;
    }
    let name = &input["subagent_type"];
    ledger::append(&[
        ("cli", json!("cursor")),
        ("event", json!(event)),
        ("id", json!(js::string(&id))),
        ("parent_id", opt(&input["parent_conversation_id"])),
        ("name", if js::truthy(name) { json!(js::string(name)) } else { Value::Null }),
        ("transcript", json!(transcript)),
        ("status", if event == "stop" && input["status"] == "error" { json!("error") } else { Value::Null }),
    ]);
}

/// opencode, through its thin plugin (`hooks/opencode-subagent.js`, PRD-533 Q3a): stdin is
/// `{event, state}` (a session event) or `{tool, args, state}` (`tool.execute.before`), stdout
/// the new `state` the plugin keeps for the next call: `main` (the main session id),
/// `children` (child session id → parent id) and `top` (whether this opencode is the pane's
/// top-level CLI, asked once). Child sessions (a `parentID`, the `task` tool's sub-agents) get
/// start / stop ledger lines; the main session sets agent_session_id (ADR-009) and the
/// working / idle / error status (ADR-011 §3), and going idle pastes the next queued
/// `cdamux say` prompt (docs/say.md); every tool call of a worker feeds the stuck detector
/// (ADR-023 6b). The plugin spawns this binary directly, so the process walk starts at
/// opencode itself (the parent).
fn opencode(input: &Value) -> Value {
    let mut state = input["state"].as_object().cloned().unwrap_or_default();
    let mut children = state.get("children").and_then(Value::as_object).cloned().unwrap_or_default();
    let main = state.get("main").cloned().unwrap_or(Value::Null);
    let p = &input["event"]["properties"];
    match input["event"]["type"].as_str() {
        // shortcut: a child resumed after going idle is not shown again; revisit if opencode
        // reuses child sessions.
        Some("session.created") => opencode_add(&mut state, &mut children, &p["info"]),
        // A reported `idle` beats the pane heuristic, so busy must be reported too.
        Some("session.status") if p["status"]["type"] == "busy" && js::truthy(&main) && p["sessionID"] == main => {
            ledger::set_agent_state(Some("working"), None, None);
        }
        Some("session.idle") => opencode_stop(&main, &mut children, &p["sessionID"], None),
        Some("session.error") => opencode_stop(&main, &mut children, &p["sessionID"], Some("error")),
        Some("session.deleted") => opencode_stop(&main, &mut children, &p["info"]["id"], None),
        _ => {}
    }
    if input.get("tool").is_some() && !ledger::env("CDAMUX_AGENT_ID").is_empty() {
        // A nested `opencode run` (tool call) must not log the parent's tool calls.
        let top = match state.get("top").and_then(Value::as_bool) {
            Some(t) => t,
            None => ledger::is_top_level_hook(ledger::ppid()),
        };
        state.insert("top".into(), json!(top));
        if top {
            ledger::log_tool_call(&input["tool"], &input["args"]);
        }
    }
    state.insert("children".into(), Value::Object(children));
    Value::Object(state)
}

fn opencode_add(state: &mut Map<String, Value>, children: &mut Map<String, Value>, info: &Value) {
    if js::truthy(&info["id"]) && !js::truthy(&info["parentID"]) {
        state.insert("main".into(), info["id"].clone());
        ledger::set_agent_session_id(&info["id"], ledger::ppid());
        ledger::set_agent_state(Some("idle"), None, None);
        return;
    }
    let id = js::string(&info["id"]);
    if !js::truthy(&info["parentID"]) || children.contains_key(&id) {
        return;
    }
    children.insert(id.clone(), info["parentID"].clone());
    ledger::append(&[
        ("cli", json!("opencode")),
        ("event", json!("start")),
        ("id", info["id"].clone()),
        ("parent_id", info["parentID"].clone()),
        ("name", opt(&info["title"])),
    ]);
}

fn opencode_stop(main: &Value, children: &mut Map<String, Value>, id: &Value, status: Option<&str>) {
    if js::truthy(id) && id == main {
        ledger::set_agent_state(Some(if status == Some("error") { "error" } else { "idle" }), None, None);
        if status != Some("error") {
            ledger::drain_say();
        }
        return;
    }
    let Some(parent) = children.remove(&js::string(id)) else { return };
    ledger::append(&[
        ("cli", json!("opencode")),
        ("event", json!("stop")),
        ("id", id.clone()),
        ("parent_id", parent),
        ("status", json!(status)),
    ]);
}

pub fn run(args: &[String]) -> u8 {
    let input = js::parse(&js::read_stdin()).filter(|v| !v.is_null());
    match args.first().map(String::as_str) {
        Some("claude") => {
            if let Some(i) = &input {
                claude(i);
            }
        }
        Some("cursor") => cursor(input.as_ref()),
        Some("opencode") => {
            let state = opencode(input.as_ref().unwrap_or(&Value::Null));
            ledger::print_line(&state.to_string());
        }
        _ => eprintln!("usage: cda-hook subagent <claude|cursor|opencode>"),
    }
    0
}

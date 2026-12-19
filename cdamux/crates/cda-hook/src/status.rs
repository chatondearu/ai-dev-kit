//! `cda-hook status`: status adapter for Claude / Cursor / Codex / Grok / Antigravity hooks
//! (ADR-011 §3 + §4, ADR-018; was `hooks/status.js`). Maps lifecycle events to
//! `cdamux state append agents <id> {"status":…,"turn":…}`. `turn` (`running` from prompt
//! submit / permission request, `ended` at turn end) is never sticky: `cdamux msg` types its
//! wake line only into a pane whose turn ended.
//!
//! Message bodies never reach a pane: a Claude turn end with unread messages blocks the stop
//! and hands them over as the reason; a prompt submit injects them; both ack them. A Claude
//! orchestrator gets them only on the wake line: any other prompt (human, `say`) gets one
//! unacked digest line, and its turn end hands over only `ask` / `error` (ADR-023 rules 2–3,
//! `turn_kind` on the record). Workers are unchanged. Other clients on these events (codex)
//! keep the unacked digest: `msg read --ack` is theirs. A turn end holds `done` / `report`
//! lines that are not due yet (`cdamux msg due`).
//!
//! Only the pane's top-level CLI has effects: a nested `claude -p` (tool call) inherits the
//! agent id and must not take the parent's inbox nor flip its status / turn. Turn end of an
//! orchestrator also records its reply in the events feed (docs/events.md; a tool-only stop
//! with no assistant prose becomes a `status` item, never a `reply`), and pastes the next
//! queued `cdamux say` prompt (docs/say.md). Hand-over decisions go to the production hook
//! log `$CDAMUX_HOME/logs/hooks.log`. Fail-open, local, fast; no-op without
//! CDAMUX_AGENT_ID / @cdamux_id or without `cdamux` on PATH. Stickiness: done/error/blocked
//! stay until the next `working`.
//!
//! Cursor: sessionStart/sessionEnd → idle (`turn: exited` on sessionEnd); beforeSubmitPrompt
//! and pre-exec permission hooks → working/`turn: running` when fired (cannot inject context,
//! see docs); stop → idle + followup_message digest (`turn` stays running when a followup is
//! queued; ended when the turn ends). Print-mode (`cursor-agent -p`) may omit
//! beforeSubmitPrompt: pre-exec still marks running when tools fire. postToolUse lifts idle →
//! working and `turn` to `running`.

use crate::ledger::{self, hook_log, resolve_agent_id};
use crate::{js, push_guard};
use serde_json::{json, Value};
use std::io::Write;

/// Cursor has no Trust/Auto-review hook (docs: permission events are preToolUse /
/// beforeShellExecution / beforeMCPExecution / beforeReadFile). needs_input stays the pane
/// heuristic. The hook never answers `allow` for the user. "No opinion" is no output + exit
/// 1: the docs define no neutral answer, exit 0 with no output is undefined (Agents Window: a
/// malformed response blocks; terminal UI: exit 0 allows), and a non-zero exit other than 2
/// is "hook failed, action proceeds" in both (`failClosed` unset). Only a cdamux worker gets
/// a `deny` (+ exit 2), see [`worker_denial`].
fn cursor_perm(event: &str) -> bool {
    matches!(event, "preToolUse" | "beforeShellExecution" | "beforeMCPExecution" | "beforeReadFile")
}

/// Files a worker never reads (same as the Claude worker deny list, ADR-019).
const SECRET_DIRS: [&str; 4] = [".ssh", ".gnupg", ".aws", ".config/gh"];

fn mapped(event: &str) -> Option<&'static str> {
    Some(match event {
        "UserPromptSubmit" | "beforeSubmitPrompt" | "PreInvocation" => "working",
        "Stop" | "stop" | "PostInvocation" | "SessionStart" | "sessionStart" | "SessionEnd" | "sessionEnd" => "idle",
        "PermissionRequest" => "needs_input",
        _ => return None,
    })
}

struct Hook {
    event: String,
    antigravity: bool,
    answered: bool,
    denied: bool,
}

impl Hook {
    // Flushed at once: printed before any slower step, so a hook killed later still hands
    // it over.
    fn write_json(&mut self, v: &Value) {
        self.answered = true;
        let mut out = std::io::stdout();
        let _ = out.write_all(format!("{v}\n").as_bytes());
        let _ = out.flush();
    }

    /// What each client expects from a hook that does nothing.
    fn write_noop(&mut self) {
        match self.event.as_str() {
            "beforeSubmitPrompt" => self.write_json(&json!({ "continue": true })),
            "Stop" if self.antigravity => self.write_json(&json!({ "decision": "allow" })),
            "stop" | "sessionStart" | "sessionEnd" | "postToolUse" | "postToolUseFailure" => self.write_json(&json!({})),
            _ => {}
        }
    }

    fn deny(&mut self, why: &str) {
        self.denied = true;
        self.write_json(&json!({ "permission": "deny", "user_message": why, "agent_message": why }));
        eprintln!("{why}");
        hook_log(resolve_agent_id().as_deref(), "worker_guard_deny", &[("event", json!(self.event))]);
    }

    fn main(&mut self, input: &Value) {
        if cursor_perm(&self.event) {
            // Exit now: a hook killed at Cursor's timeout fails open.
            if let Some(why) = worker_denial(&self.event, input) {
                return self.deny(&why);
            }
        }
        // Claude fires this before every tool call in every session: leave non-cdamux panes
        // before the tmux / ps walk of is_top_level_hook.
        if self.event == "PreToolUse" && ledger::env("CDAMUX_AGENT_ID").is_empty() {
            return;
        }
        if !ledger::is_top_level_hook(ledger::ppid()) {
            return self.write_noop();
        }
        if self.event == "PreToolUse" {
            return ledger::log_tool_call(&input["tool_name"], &input["tool_input"]);
        }
        let ev = self.event.clone();
        let ev = ev.as_str();
        let mut status = mapped(ev);
        if ev == "postToolUse" || ev == "postToolUseFailure" || cursor_perm(ev) {
            if ev == "postToolUse" {
                ledger::log_tool_call(&input["tool_name"], &input["tool_input"]);
            }
            lift_idle();
            return self.write_noop();
        }
        // Claude also fires Notification as `idle_prompt` ~60 s after a turn ends; only a
        // permission prompt means needs_input (older payloads have no type: match the text).
        if ev == "Notification" {
            let t = &input["notification_type"];
            let perm = if js::truthy(t) {
                *t == "permission_prompt"
            } else {
                let msg = if js::truthy(&input["message"]) { js::string(&input["message"]) } else { String::new() };
                msg.to_lowercase().contains("permission")
            };
            if perm {
                status = Some("needs_input");
            }
        }
        let id = resolve_agent_id();
        let id = id.as_deref();
        let claude = ledger::read_agent_field(id, "client").as_deref() == Some("claude");
        // Claude turn end with unread messages: keep the turn going and hand them over (Q21).
        // Taken (acked) before `turn: ended` is written, so nothing typed lands mid-turn; a
        // line appended after this read is left to the `msg wake` backstop. At most
        // MAX_STOP_BLOCKS in a row; then the turn ends and the rest waits for the wake line.
        // Wake policy per kind (ADR-018 amendment 2026-12-07): a turn end whose unread lines
        // are only `done` / `report` not due yet hands nothing over, so they start no turn of
        // their own; the `msg wake` backstop types the wake line once they are due.
        // A Claude orchestrator's turn started by a human or `say` prompt (ADR-023 rule 3)
        // hands over only when an `ask` / `error` is unread (then the whole inbox rides, one
        // cursor); every other kind waits for the waker, due or not. Workers, a wake turn, an
        // unknown kind and other clients keep the per-kind wake policy above.
        let owner = claude && ledger::read_agent_field(id, "role").as_deref() == Some("orchestrator");
        let turn_end = ev == "Stop" || ev == "stop";
        let pending = if turn_end { ledger::read_unread_messages(id) } else { Vec::new() };
        let last_kind = if ev == "Stop" && owner { ledger::read_agent_field(id, "turn_kind") } else { None };
        let owner_turn = matches!(last_kind.as_deref(), Some("human" | "say"));
        let urgent = |m: &Value| m["kind"] == "ask" || m["kind"] == "elevate" || m["kind"] == "error";
        let held = !pending.is_empty()
            && if owner_turn { !pending.iter().any(urgent) } else { !ledger::inbox_due(id, &pending) };
        if held {
            let mut extra = vec![("unread", json!(pending.len()))];
            if owner_turn {
                extra.push(("turn_kind", json!(last_kind)));
            }
            hook_log(id, "handover_held", &extra);
        }
        let unread = if ev == "Stop" && claude && !held { pending.len() } else { 0 };
        if unread > 0 && !ledger::take_stop_block(js::truthy(&input["stop_hook_active"])) {
            hook_log(id, "stop_block_cap", &[("unread", json!(unread))]);
        } else if unread > 0 {
            let msgs = ledger::take_unread();
            if !msgs.is_empty() {
                self.write_json(&json!({ "decision": "block", "reason": ledger::format_messages(&msgs) }));
                hook_log(id, "stop_handover", &[("ids", ids(&msgs))]);
                ledger::record_reply(input);
                return;
            }
            hook_log(id, "handover_ack_failed", &[("unread", json!(unread))]);
        }
        let digest = if (ev == "stop" || !claude) && !held { ledger::unread_digest() } else { String::new() };
        let loop_count = ledger::number_or_zero(&input["loop_count"]);
        if ev == "stop" && !digest.is_empty() && loop_count == 0.0 {
            lift_idle();
            status = None;
        }
        let mut turn = match status {
            Some("working" | "needs_input") => Some("running"),
            Some("idle") if turn_end => Some("ended"),
            _ => None,
        };
        // The CLI exited; its pane may be a shell now: never type into it.
        if ev == "SessionEnd" || ev == "sessionEnd" {
            turn = Some("exited");
        }
        let kind = (ev == "UserPromptSubmit" && owner).then(|| ledger::turn_kind(&input["prompt"]));
        ledger::set_agent_state(status, turn, kind);
        if turn_end {
            ledger::record_reply(input);
        }
        // Not when a Cursor stop queued a followup (status None): that turn is still running.
        if status == Some("idle") && turn_end {
            ledger::drain_say();
        }

        if ev == "beforeSubmitPrompt" {
            // Cursor cannot inject additional_context here (continue / user_message only).
            return self.write_json(&json!({ "continue": true }));
        }
        if ev == "UserPromptSubmit" || (ev == "Stop" && !claude && !self.antigravity && !js::truthy(&input["stop_hook_active"])) {
            // Claude: bodies injected and acked; an orchestrator gets them only on the wake
            // line, any other prompt one digest line that acks nothing (ADR-023 rule 2).
            // Other clients keep the unacked digest.
            let msgs = if claude && (!owner || kind == Some("wake")) { ledger::take_unread() } else { Vec::new() };
            let own = if owner { ledger::digest_line(&ledger::read_unread_messages(id)) } else { digest };
            let context = if msgs.is_empty() { own } else { ledger::format_messages(&msgs) };
            if !context.is_empty() {
                self.write_json(&json!({ "hookSpecificOutput": { "hookEventName": ev, "additionalContext": context } }));
                if msgs.is_empty() {
                    let mut extra = vec![("event", json!(ev))];
                    if let Some(k) = kind {
                        extra.push(("turn_kind", json!(k)));
                    }
                    hook_log(id, "digest", &extra);
                } else {
                    hook_log(id, "prompt_handover", &[("event", json!(ev)), ("ids", ids(&msgs))]);
                }
            }
            return;
        }
        if ev == "Stop" {
            // Antigravity Stop requires `decision`; any value other than continue allows stop.
            if self.antigravity {
                self.write_json(&json!({ "decision": "allow" }));
            }
            return;
        }
        if ev == "stop" {
            // Cursor stop: followup_message continues the turn. Cap at first auto-loop.
            if !digest.is_empty() && loop_count == 0.0 {
                self.write_json(&json!({ "followup_message": digest }));
                hook_log(id, "followup_digest", &[]);
            } else {
                self.write_json(&json!({}));
            }
            return;
        }
        if ev == "sessionStart" || ev == "sessionEnd" {
            self.write_json(&json!({}));
        }
    }
}

fn ids(msgs: &[Value]) -> Value {
    Value::Array(msgs.iter().map(|m| m["id"].clone()).collect())
}

/// `working` only from idle / unset: sticky done/error/blocked (open ask) must survive.
/// `turn` is not sticky; written only when it changes (postToolUse fires per tool).
fn lift_idle() {
    let id = resolve_agent_id();
    let cur = ledger::read_agent_status(id.as_deref());
    let status = matches!(cur.as_deref(), None | Some("idle")).then_some("working");
    let turn = (ledger::read_agent_field(id.as_deref(), "turn").as_deref() != Some("running")).then_some("running");
    ledger::set_agent_state(status, turn, None);
}

/// Best-effort guard of a Cursor worker (ADR-019 amendment 2026-12-07 (b); not a boundary:
/// the worker can rewrite its record or these files): why this pre-exec event is denied, or
/// `None` (no opinion). A cdamux worker's shell commands go through the push guard with the
/// arguments `worker spawn` wrote to `settings/<host>.guard.json`, judged in-process; MCP
/// tools and secret dirs are refused, and tools named *web* unless spawned with web. Once the
/// session is known to be a worker, any failure denies. Runs before the top-level check: a
/// nested CLI of a worker inherits its agent id and is guarded too.
fn worker_denial(event: &str, input: &Value) -> Option<String> {
    let id = resolve_agent_id()?;
    // shortcut: no readable record, not known as a worker; fails open.
    let rec = ledger::read_agent_record(&id)?;
    if rec["role"] != "worker" {
        return None;
    }
    Some(match event {
        "beforeMCPExecution" => "MCP tools are not on the worker allowlist".into(),
        "beforeReadFile" => {
            let fp = &input["file_path"];
            let p = js::resolve(&js::current_dir(), &if js::truthy(fp) { js::string(fp) } else { String::new() });
            // A link in the worktree to ~/.ssh is still ~/.ssh: compare real paths too.
            let real = |f: &str| js::realpath(f).unwrap_or_else(|| f.to_string());
            let home = ledger::home();
            let homes = [home.clone(), real(&home)];
            let secret = [p.clone(), real(&p)]
                .iter()
                .any(|f| homes.iter().any(|h| SECRET_DIRS.iter().any(|d| f.starts_with(&format!("{}/", js::resolve(h, d))))));
            return secret.then(|| format!("{p} is outside what a worker may read"));
        }
        "preToolUse" => {
            let name = if js::truthy(&input["tool_name"]) { js::string(&input["tool_name"]) } else { String::new() };
            if rec["web"] != true && name.to_lowercase().contains("web") {
                return Some("web tools are off for this worker (no --web)".into());
            }
            // A shell tool seen here too: guarded even if beforeShellExecution never fires.
            let cmd = &input["tool_input"]["command"];
            return if cmd.is_string() { guard_shell(&rec, cmd, &input["cwd"]) } else { None };
        }
        _ => return guard_shell(&rec, &input["command"], &input["cwd"]),
    })
}

/// The push guard's verdict on shell command `cmd` of worker `rec`, judged in-process with
/// the arguments of its guard file (`<cda-hook> push-guard <own> <default> <worktree>
/// <kit>`); a guard file that cannot be read or is not that shape denies.
fn guard_shell(rec: &Value, cmd: &Value, cwd: &Value) -> Option<String> {
    let Some(cmd) = cmd.as_str().filter(|c| !js::trim(c).is_empty()) else {
        return Some("worker guard: no command in the hook payload".into());
    };
    let host = if js::truthy(&rec["host"]) { js::string(&rec["host"]) } else { String::new() };
    if host.is_empty() || host.contains('/') {
        return Some("worker guard: no host on the agent record".into());
    }
    let file = ledger::state_dir("settings").join(format!("{host}.guard.json"));
    let Some(g) = std::fs::read_to_string(file).ok().and_then(|s| js::parse(&s)) else {
        return Some("worker guard failed to run".into());
    };
    let argv = g["argv"].as_array().filter(|a| a.first().and_then(Value::as_str).is_some_and(|b| b.starts_with('/')));
    let Some(argv) = argv.filter(|a| a.get(1).is_some_and(|s| s == "push-guard")) else {
        return Some("worker guard: no guard argv in the guard file".into());
    };
    let args: Vec<String> = argv[2..].iter().map(js::string).collect();
    let cwd = if js::truthy(cwd) { js::string(cwd) } else { js::current_dir() };
    let cmd = cmd.to_string();
    within(GUARD_TIMEOUT, move || push_guard::verdict(&args, &cmd, &cwd))
        .unwrap_or_else(|| Some("worker guard failed to run".into()))
}

/// The JS spawned the guard with a 4 s timeout (Cursor kills the hook at 5 s, which lets
/// the action through): a slower or panicking guard denies.
const GUARD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(4000);

/// `f()` on a thread, `None` when it panics or outlives `limit` (the thread is left behind;
/// the process exits right after).
fn within<T: Send + 'static>(limit: std::time::Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit).ok()
}

pub fn run() -> u8 {
    let raw = js::read_stdin();
    let input = js::parse(&raw).filter(|v| !v.is_null());
    let pick = |v: &Value| js::truthy(v).then(|| js::string(v));
    let event = input
        .as_ref()
        .and_then(|i| pick(&i["hook_event_name"]).or_else(|| pick(&i["hookEventName"])).or_else(|| pick(&i["event"])))
        .unwrap_or_default();
    let antigravity = input.as_ref().is_some_and(|i| js::truthy(&i["hookEventName"]) && !js::truthy(&i["hook_event_name"]));
    let mut hook = Hook { event, antigravity, answered: false, denied: false };
    if let Some(input) = &input {
        hook.main(input);
    }
    if !hook.answered {
        hook.write_noop();
    }
    // Cursor pre-exec: exit 2 blocks whatever it makes of the JSON; exit 1 is "no opinion".
    if hook.denied {
        2
    } else if cursor_perm(&hook.event) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::within;
    use std::time::Duration;

    #[test]
    fn within_gives_none_on_timeout_or_panic() {
        assert_eq!(within(Duration::from_secs(5), || 7), Some(7));
        assert_eq!(within(Duration::from_millis(20), || std::thread::sleep(Duration::from_secs(2))), None);
        assert_eq!(within(Duration::from_secs(5), || -> u8 { panic!("guard bug") }), None);
    }
}

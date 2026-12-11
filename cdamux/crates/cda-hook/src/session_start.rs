//! `cda-hook session-start`: Claude Code SessionStart / Cursor sessionStart / Antigravity and
//! Grok SessionStart adapter (was `hooks/session-start.js`). Stores the CLI's conversation id
//! as agent_session_id in the restore record of the tmux session it runs in (ADR-009), so
//! `cdamux restore` resumes the conversation that is live now (after /clear, /resume, a new
//! chat). Only an existing record is updated. Also sets agent status to idle (ADR-011 §3), and
//! `turn: ended` after a resume or /clear (a restored session fires no Stop for the turn that
//! died; ADR-018). Never at startup (the first prompt follows) or compaction (it can run
//! mid-turn). Fail-open: always exit 0; local only.

use crate::{js, ledger};
use serde_json::Value;

/// The first truthy of `vals` (`a || b || c`), `Null` when none.
fn first<'a>(vals: &[&'a Value]) -> &'a Value {
    vals.iter().copied().find(|v| js::truthy(v)).unwrap_or(&Value::Null)
}

pub fn run() -> u8 {
    let input = js::parse(&js::read_stdin()).filter(|v| !v.is_null());
    let name = input.as_ref().map_or(String::new(), |i| {
        let n = first(&[&i["hook_event_name"], &i["hookEventName"]]);
        if js::truthy(n) {
            js::string(n)
        } else {
            String::new()
        }
    });
    if let Some(i) = &input {
        // Cursor documents session_id as "same as conversation_id". Antigravity: camelCase
        // conversationId on SessionStart; Grok Build: camelCase sessionId.
        if name == "SessionStart" {
            ledger::set_agent_session_id(first(&[&i["session_id"], &i["conversationId"], &i["sessionId"]]), ledger::ppid());
        } else if name == "sessionStart" {
            ledger::set_agent_session_id(first(&[&i["session_id"], &i["conversation_id"]]), ledger::ppid());
        }
        let ended = name == "SessionStart" && (i["source"] == "resume" || i["source"] == "clear");
        // A nested CLI (tool call) must not reset the parent's status / turn.
        if ledger::is_top_level_hook(ledger::ppid()) {
            ledger::set_agent_state(Some("idle"), ended.then_some("ended"), None);
        }
    }
    // Claude adds SessionStart stdout to the context: print nothing there. Cursor expects JSON.
    if name == "sessionStart" {
        ledger::print_line("{}");
    }
    0
}

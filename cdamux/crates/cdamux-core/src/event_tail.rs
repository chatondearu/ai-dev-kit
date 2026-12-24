//! The last events of an agent or a task, as plain lines (`r` in the TUI). Event text is
//! written by agents: nothing that drives a terminal may reach the screen.

use serde_json::Value;

/// Payload fields worth a place on the line, in this order.
const FIELDS: [&str; 14] = [
    "from", "to", "kind", "status", "phase", "tool", "column", "model", "input", "output", "amount", "unit", "message", "text",
];

/// One event of the view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLine {
    /// Epoch ms.
    pub ts: u64,
    pub text: String,
}

/// Control characters and bidirectional overrides become spaces.
fn clean(s: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    s.chars().map(|c| if hidden(c) { ' ' } else { c }).collect()
}

fn line(ev: &Value) -> EventLine {
    let mut text = ev["type"].as_str().unwrap_or("?").to_string();
    for key in FIELDS {
        match &ev["data"][key] {
            Value::String(s) if !s.is_empty() => text.push_str(&format!(" {key}={s}")),
            Value::Number(n) => text.push_str(&format!(" {key}={n}")),
            _ => {}
        }
    }
    EventLine { ts: ev["ts"].as_u64().unwrap_or(0), text: clean(&text) }
}

/// The last `n` events that `agent` wrote, sent or received, or that are about `task`,
/// newest last. `events` are in log order.
pub fn tail(events: &[Value], agent: Option<&str>, task: Option<&str>, n: usize) -> Vec<EventLine> {
    let is = |v: &Value, id: Option<&str>| id.is_some() && v.as_str() == id;
    let mine = |ev: &&Value| {
        let kind = ev["type"].as_str().unwrap_or("");
        let data = &ev["data"];
        is(&ev["actor"]["agent"], agent)
            || (kind == "msg" && (is(&data["from"], agent) || is(&data["to"], agent)))
            || (kind.starts_with("agent.") && is(&data["id"], agent))
            || is(&ev["task"], task)
            || (kind.starts_with("task.") && is(&data["id"], task))
    };
    let mut out: Vec<EventLine> = events.iter().rev().filter(mine).take(n).map(line).collect();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn last_events_of_one_agent_hold_no_control_character() {
        let mut events: Vec<Value> = (0..30)
            .map(|i| json!({"type": "agent.status", "ts": i, "actor": {"agent": "a-1"}, "data": {"status": "working"}}))
            .collect();
        events.push(json!({"type": "msg", "ts": 30, "data": {"from": "a-2", "to": "a-1", "text": "a\u{1b}[31mred\r\n\u{9b}\u{202e}x"}}));
        events.push(json!({"type": "msg", "ts": 31, "data": {"from": "a-2", "to": "a-3", "text": "other"}}));
        let got = tail(&events, Some("a-1"), None, 20);
        assert_eq!((got.len(), got[0].ts, got[19].ts), (20, 11, 30));
        assert!(got[19].text.starts_with("msg from=a-2 to=a-1 text=a [31mred"), "{}", got[19].text);
        assert!(got.iter().all(|l| !l.text.chars().any(|c| c.is_control() || c == '\u{202e}')));
        assert!(tail(&events, Some("a-none"), None, 20).is_empty());
        assert!(tail(&events, None, None, 20).is_empty());
    }
}

//! Worker progress board (`lib/progress.sh`, PLAN-681 slice 10). The data is the `tasks`
//! projection (`phase`, `message`, `phases`, `cli|model|effort|tier`, ADR-027): nothing is
//! written under `.orch/run`, which keeps the worker logs and the `.steer` files only.

use crate::task::Task;

/// Icon of a phase: `✓` done, `✗` blocked or error, `·` pending, else the spinner `frame`.
pub fn icon(phase: &str, frame: char) -> char {
    match phase {
        "done" => '✓',
        "blocked" | "error" => '✗',
        "pending" => '·',
        _ => frame,
    }
}

/// The boxed board `orch_progress_draw` printed, one line per task: phase and message of the
/// projection, `pending` / `queued` when a task has not reported yet.
pub fn board_lines(tasks: &[&Task], frame: char) -> Vec<String> {
    let mut lines = vec!["┌─ orch workers ──────────────────────────────────────┐".to_string()];
    for t in tasks {
        let id = t.github_issue.map_or_else(|| t.id.clone(), |n| n.to_string());
        let msg: String = t.message.as_deref().unwrap_or("queued").chars().take(36).collect();
        let phase = t.phase.as_deref().unwrap_or("pending");
        lines.push(format!("│ {} #{id:<6} {phase:<8} {msg:<36} │", icon(phase, frame)));
    }
    lines.push("└─────────────────────────────────────────────────────┘".to_string());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::Tasks;
    use serde_json::{json, Value};

    fn ev(kind: &str, ts: u64, data: Value) -> Value {
        json!({"type": kind, "ts": ts, "data": data})
    }

    fn fold(events: &[Value]) -> Task {
        Tasks::fold(events).tasks.remove("7").unwrap()
    }

    fn create() -> Value {
        ev("task.create", 1_000, json!({"id": "7", "title": "t", "github_issue": 7}))
    }

    fn update(ts: u64, data: Value) -> Value {
        let mut d = data;
        d["id"] = json!("7");
        ev("task.update", ts, d)
    }

    #[test]
    fn icons_by_phase() {
        assert_eq!(icon("done", 'x'), '✓');
        assert_eq!(icon("blocked", 'x'), '✗');
        assert_eq!(icon("error", 'x'), '✗');
        assert_eq!(icon("pending", 'x'), '·');
        assert_eq!(icon("agent", '⠋'), '⠋', "spinner frame for an active phase");
    }

    #[test]
    fn one_history_entry_per_phase_change_and_pending_resets() {
        let t = fold(&[
            create(),
            update(2_000, json!({"phase": "agent", "message": "iter 1/10"})),
            update(3_000, json!({"phase": "agent", "message": "iter 2"})),
            update(4_000, json!({"phase": "verify", "message": "make test"})),
        ]);
        let seen: Vec<(&str, u64)> = t.phases.iter().map(|m| (m.phase.as_str(), m.started_at)).collect();
        assert_eq!(seen, [("agent", 2), ("verify", 4)], "started_at is epoch seconds");
        assert_eq!((t.phase.as_deref(), t.message.as_deref()), (Some("verify"), Some("make test")));

        let t = fold(&[create(), update(2_000, json!({"phase": "agent"})), update(3_000, json!({"phase": "pending"}))]);
        assert_eq!(t.phases.iter().map(|m| m.phase.as_str()).collect::<Vec<_>>(), ["pending"]);
    }

    #[test]
    fn history_is_bounded() {
        let mut events = vec![create()];
        for i in 0..60u64 {
            events.push(update(1_000 * (i + 2), json!({"phase": if i % 2 == 0 { "agent" } else { "verify" }})));
        }
        assert_eq!(fold(&events).phases.len(), crate::task::MAX_PHASES);
    }

    #[test]
    fn agent_fields_are_kept_replaced_dropped_and_cleared_by_pending() {
        let agent = json!({"phase": "agent", "cli": "claude", "model": "sonnet", "effort": "high", "tier": "medium"});
        let t = fold(&[create(), update(2_000, agent.clone()), update(3_000, json!({"phase": "verify", "message": "make test"}))]);
        let got = [&t.cli, &t.model, &t.effort, &t.tier].map(|f| f.as_deref());
        assert_eq!(got, [Some("claude"), Some("sonnet"), Some("high"), Some("medium")], "kept across phase writes");
        assert_eq!(t.phase.as_deref(), Some("verify"));

        let t = fold(&[
            create(),
            update(2_000, agent),
            update(3_000, json!({"cli": "agent", "model": "auto", "effort": "", "tier": "pinned"})),
        ]);
        let got = [&t.cli, &t.model, &t.effort, &t.tier].map(|f| f.as_deref());
        assert_eq!(got, [Some("agent"), Some("auto"), None, Some("pinned")], "replaced as a set, empty dropped");

        let t = fold(&[create(), update(2_000, json!({"cli": "claude"})), update(3_000, json!({"phase": "pending"}))]);
        assert!(t.cli.is_none(), "pending (a new run) clears the agent fields");
    }

    #[test]
    fn board_has_a_row_per_task_with_queued_defaults() {
        let t = fold(&[create(), update(2_000, json!({"phase": "agent", "message": "iter 1/10"}))]);
        let fresh = Task { id: "8".into(), ..Task::default() };
        let lines = board_lines(&[&t, &fresh], '⠋');
        assert_eq!(lines.len(), 4);
        assert!(lines[1].starts_with("│ ⠋ #7      agent    iter 1/10"), "{}", lines[1]);
        assert!(lines[2].starts_with("│ · #8      pending  queued"), "{}", lines[2]);
    }
}

//! Worker stuck detector (ADR-023 guard 6b, F9). A `working` worker that repeats the
//! same tool call `[orchestrator].stuck_repeat_calls` times in a row (hook log `tool`
//! lines), or whose pane tail stays unchanged for `stuck_quiet_mins` while its `turn` is
//! `running`, gets its parent one `error` per stuck episode. The sticky status is kept.
//! Runs inside [`crate::restore::tick_long_blocked`] (at most once a minute).

use crate::msg::msg_send;
use crate::state::{state_list, state_update, StateKind};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// OpenHands halts on 4+ repeats; one more leaves room for a short intentional poll.
pub const DEFAULT_STUCK_REPEAT_CALLS: u32 = 5;
/// Longer than a slow verify run whose output only shows a timer.
pub const DEFAULT_STUCK_QUIET_MINS: u32 = 20;

/// Sender of the alert. Not the worker: its own `error` would replace `working` (the
/// card keeps the status), and no record exists under this id to change.
pub const STUCK_SENDER: &str = "cdamux-stuck";

/// Lines of the pane tail compared between ticks.
const TAIL_LINES: u16 = 20;

fn knob(env: &str, cfg: impl Fn(&crate::OrchestratorConfig) -> u32, default: u32) -> u32 {
    std::env::var(env)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or_else(|| crate::load_config().map_or(default, |c| cfg(&c.orchestrator)))
}

/// `CDAMUX_STUCK_REPEAT_CALLS`, else `[orchestrator].stuck_repeat_calls`, else the
/// default. `0` turns the rule off.
pub fn stuck_repeat_calls() -> u32 {
    knob("CDAMUX_STUCK_REPEAT_CALLS", |c| c.stuck_repeat_calls, DEFAULT_STUCK_REPEAT_CALLS)
}

/// `CDAMUX_STUCK_QUIET_MINS`, else `[orchestrator].stuck_quiet_mins`, else the default.
/// `0` turns the rule off.
pub fn stuck_quiet_mins() -> u32 {
    knob("CDAMUX_STUCK_QUIET_MINS", |c| c.stuck_quiet_mins, DEFAULT_STUCK_QUIET_MINS)
}

/// The pane-quiet bound in seconds, read from the shared threshold table
/// ([`crate::watchdog::silent_ms`]) so the run loop and this rule share one definition.
pub fn quiet_secs() -> u64 {
    crate::watchdog::silent_ms(crate::watchdog::Phase::Interactive).map_or(0, |ms| ms / 1000)
}

/// Mean gap between repeated calls above which the run is a poll, not a loop: a worker
/// re-running `gh pr checks --watch` past Claude's 2 min Bash timeout repeats one call
/// every ~2 min for as long as CI runs.
pub const DEFAULT_STUCK_REPEAT_MAX_GAP_SECS: u32 = 60;

/// `CDAMUX_STUCK_REPEAT_MAX_GAP_SECS`, else `[orchestrator].stuck_repeat_max_gap_secs`,
/// else the default. `0` counts a run at any pace.
pub fn stuck_repeat_max_gap_secs() -> u32 {
    knob(
        "CDAMUX_STUCK_REPEAT_MAX_GAP_SECS",
        |c| c.stuck_repeat_max_gap_secs,
        DEFAULT_STUCK_REPEAT_MAX_GAP_SECS,
    )
}

/// A trailing run of identical tool calls: length and `ts` of its first and last call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    n: u32,
    first: u64,
    last: u64,
}

impl Run {
    /// Long enough, fast enough (mean gap ≤ `max_gap`, `0` = any pace) and still going
    /// (last call within `recent` seconds: an old run never alerted must not fire on a
    /// later turn).
    fn looping(self, calls: u32, max_gap: u32, recent: u64, now: u64) -> bool {
        let gap = (self.last - self.first) / u64::from(self.n.max(2) - 1);
        calls > 0
            && self.n >= calls
            && (max_gap == 0 || gap <= u64::from(max_gap))
            && now.saturating_sub(self.last) <= recent
    }
}

/// Per agent, the trailing run of identical `tool` lines in the hook log.
// shortcut: reads `hooks.log` only, so a run cut by rotation counts from the cut.
fn repeat_runs(log: &str) -> HashMap<String, Run> {
    let mut runs: HashMap<String, (String, Run)> = HashMap::new();
    for v in log.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if v["decision"] != "tool" {
            continue;
        }
        let (Some(agent), Some(sig), Some(ts)) = (v["agent"].as_str(), v["sig"].as_str(), v["ts"].as_u64())
        else {
            continue;
        };
        let fresh = Run { n: 1, first: ts, last: ts };
        let run = runs.entry(agent.to_string()).or_insert_with(|| (String::new(), fresh));
        if run.0 == sig {
            run.1.n += 1;
            run.1.last = ts.max(run.1.last);
        } else {
            *run = (sig.to_string(), fresh);
        }
    }
    runs.into_iter().map(|(a, (_, run))| (a, run)).collect()
}

/// Letters only: timers, token counts and spinner glyphs change while nothing happens.
// shortcut: a spinner verb that rotates mid-turn still reads as a change; strip the
// status row if that hides a real stuck pane.
fn tail_sig(text: &str) -> String {
    let mut h = DefaultHasher::new();
    text.chars().filter(|c| c.is_alphabetic()).for_each(|c| c.hash(&mut h));
    format!("{:016x}", h.finish())
}

/// Scan every `working` worker with a parent; `tail` returns a tmux session's pane text.
/// One `error` per episode: `stuck_alert_ts` is claimed under the record lock and must
/// predate the episode start (first call of the run, or first tick that saw this tail).
/// Pane-tail clocks live in `logs/stuck-tails.json` (one entry per scanned worker), not
/// on the record, so a tick never bumps a record's age. Returns the alerted worker ids.
pub fn alert_stuck(now: u64, tail: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let (calls, quiet) = (stuck_repeat_calls(), quiet_secs());
    let Some(logs) = crate::paths::cdamux_state_dir("logs") else {
        return Vec::new();
    };
    let verdicts_path = logs.join(VERDICTS);
    if calls == 0 && quiet == 0 {
        let _ = std::fs::remove_file(&verdicts_path);
        return Vec::new();
    }
    // Workers stuck at this tick, with the start of the episode: what [`verdicts`] reads.
    let mut stuck: HashMap<String, u64> = HashMap::new();
    let runs = match calls {
        0 => HashMap::new(),
        _ => repeat_runs(&std::fs::read_to_string(logs.join("hooks.log")).unwrap_or_default()),
    };
    let max_gap = stuck_repeat_max_gap_secs();
    // A run counts while its last call is younger than the quiet window.
    let recent = if quiet > 0 { quiet } else { 60 * u64::from(DEFAULT_STUCK_QUIET_MINS) };
    let clocks_path = logs.join("stuck-tails.json");
    let old: HashMap<String, (String, u64)> = std::fs::read(&clocks_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut clocks = HashMap::new();
    let mut out = Vec::new();
    for (id, _, v) in state_list(StateKind::Agents) {
        let field = |k: &str| v.get(k).and_then(Value::as_str);
        if field("role") != Some("worker") || field("status") != Some("working") {
            continue;
        }
        let Some(parent) = field("parent").filter(|p| !p.is_empty()) else {
            continue;
        };
        let mut why = runs
            .get(&id)
            .filter(|run| run.looping(calls, max_gap, recent, now))
            .map(|run| (run.first, format!("{} identical tool calls in a row", run.n)));
        if let Some(text) = (quiet > 0 && field("turn") == Some("running"))
            .then(|| field("host").and_then(&tail))
            .flatten()
        {
            let sig = tail_sig(&text);
            let since = old.get(&id).filter(|(s, _)| *s == sig).map_or(now, |&(_, ts)| ts);
            let secs = now.saturating_sub(since);
            if why.is_none() && secs >= quiet {
                why = Some((since, format!("pane unchanged for {} min while its turn runs", secs / 60)));
            }
            clocks.insert(id.clone(), (sig, since));
        }
        let Some((since, what)) = why else {
            continue;
        };
        stuck.insert(id.clone(), since);
        let claimed = state_update(StateKind::Agents, &id, |cur| {
            let mut cur = cur?;
            let alerted = cur.get("stuck_alert_ts").and_then(Value::as_u64).unwrap_or(0);
            if cur.get("status").and_then(Value::as_str) != Some("working") || alerted >= since {
                return None;
            }
            cur.as_object_mut()?.insert("stuck_alert_ts".into(), now.into());
            Some(cur)
        });
        if !matches!(claimed, Ok(true)) {
            continue;
        }
        let who = field("name").unwrap_or(&id);
        let host = field("host").unwrap_or(who);
        let text = format!(
            "worker {who} ({id}) looks stuck: {what}. Check it (cdamux capture {host}) and nudge or stop it; one alert per episode."
        );
        let _ = msg_send(STUCK_SENDER, parent, "error", &text, None, None);
        out.push(id);
    }
    if quiet > 0 {
        if let Ok(json) = serde_json::to_vec(&clocks) {
            let _ = std::fs::create_dir_all(&logs).and_then(|()| std::fs::write(&clocks_path, json));
        }
    }
    if let Ok(json) = serde_json::to_vec(&stuck) {
        let _ = std::fs::create_dir_all(&logs).and_then(|()| crate::state::write_atomic(&verdicts_path, &json));
    }
    out
}

const VERDICTS: &str = "stuck.json";

/// The detector's current verdict: agent id → start of its stuck episode (unix seconds).
/// A worker that left `working` since the last tick is dropped at once.
pub fn verdicts() -> HashMap<String, u64> {
    let file = crate::paths::cdamux_state_dir("logs").and_then(|d| std::fs::read(d.join(VERDICTS)).ok());
    let mut stuck: HashMap<String, u64> = file.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    stuck.retain(|id, _| {
        let record = crate::state::state_get(StateKind::Agents, id).ok().flatten();
        record.is_some_and(|r| r["status"] == "working")
    });
    stuck
}

/// [`alert_stuck`] on live panes (`tmux capture-pane` of each worker's host session).
pub fn alert_stuck_live(now: u64) -> Vec<String> {
    alert_stuck(now, |host| crate::capture::capture_session(host, TAIL_LINES, true).ok().map(|c| c.text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::env_lock;
    use crate::state::{state_get, state_set};
    use std::path::Path;

    fn setup(dir: &Path, repeat: &str, quiet: &str) {
        std::env::set_var("CDAMUX_HOME", dir);
        std::env::set_var("TMUX_TMPDIR", dir);
        std::env::set_var("CDAMUX_STUCK_REPEAT_CALLS", repeat);
        std::env::set_var("CDAMUX_STUCK_QUIET_MINS", quiet);
        std::env::set_var("CDAMUX_STUCK_REPEAT_MAX_GAP_SECS", "60");
        state_set(StateKind::Agents, "a-par", &serde_json::json!({"id": "a-par", "role": "orchestrator"})).unwrap();
        state_set(
            StateKind::Agents,
            "a-w",
            &serde_json::json!({"id": "a-w", "role": "worker", "parent": "a-par", "name": "api",
                "host": "h-w", "status": "working", "turn": "running"}),
        )
        .unwrap();
    }

    fn teardown() {
        for k in [
            "CDAMUX_HOME",
            "TMUX_TMPDIR",
            "CDAMUX_STUCK_REPEAT_CALLS",
            "CDAMUX_STUCK_QUIET_MINS",
            "CDAMUX_STUCK_REPEAT_MAX_GAP_SECS",
        ] {
            std::env::remove_var(k);
        }
    }

    fn log_tools(dir: &Path, calls: &[(u64, &str, &str)]) {
        use std::io::Write;
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("logs/hooks.log")).unwrap();
        for (ts, agent, sig) in calls {
            let line = serde_json::json!({"ts": ts, "src": "hook", "agent": agent, "decision": "tool", "tool": "Bash", "sig": sig});
            writeln!(f, "{line}").unwrap();
        }
    }

    fn inbox(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("inbox/a-par.jsonl")).unwrap_or_default()
    }

    #[test]
    fn repeated_tool_calls_alert_the_parent_once_per_episode() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), "5", "0");
        // Another agent's calls interleave without breaking a-w's run.
        log_tools(dir.path(), &[(100, "a-w", "s1"), (101, "a-w", "s2"), (102, "a-x", "s2")]);
        log_tools(dir.path(), &[(103, "a-w", "s2"), (104, "a-w", "s2"), (105, "a-w", "s2")]);
        assert!(alert_stuck(200, |_| None).is_empty(), "4 in a row is below the threshold");

        log_tools(dir.path(), &[(106, "a-w", "s2")]);
        assert_eq!(alert_stuck(200, |_| None), ["a-w"]);
        log_tools(dir.path(), &[(107, "a-w", "s2")]);
        assert!(alert_stuck(300, |_| None).is_empty(), "same episode: no second line");
        let lines = inbox(dir.path());
        assert_eq!(lines.lines().count(), 1, "{lines}");
        assert!(lines.contains(r#""kind":"error""#) && lines.contains("5 identical tool calls"), "{lines}");
        assert_eq!(state_get(StateKind::Agents, "a-w").unwrap().unwrap()["status"], "working");

        // A different call ends the episode; a new run of 5 is a new one.
        log_tools(dir.path(), &[(400, "a-w", "s3"), (401, "a-w", "s3"), (402, "a-w", "s3"), (403, "a-w", "s3"), (404, "a-w", "s3")]);
        assert_eq!(alert_stuck(500, |_| None), ["a-w"]);

        // Not `working` (sticky blocked, done…): never alerted.
        log_tools(dir.path(), &[(600, "a-w", "s4"), (601, "a-w", "s4"), (602, "a-w", "s4"), (603, "a-w", "s4"), (604, "a-w", "s4")]);
        crate::state::state_append(StateKind::Agents, "a-w", &serde_json::json!({"status": "blocked"})).unwrap();
        assert!(alert_stuck(700, |_| None).is_empty());
        teardown();
    }

    #[test]
    fn unchanged_pane_tail_alerts_once_and_a_change_resets_the_clock() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), "0", "10");
        let t0 = 1_000;
        let same = |_: &str| Some("✻ Running cargo test… (12s · 340 tokens)\n".to_string());
        assert!(alert_stuck(t0, same).is_empty(), "first sight starts the clock");
        // Only digits and glyphs moved: still the same tail.
        let ticking = |_: &str| Some("✽ Running cargo test… (9m 58s · 1.2k tokens)\n".to_string());
        assert!(alert_stuck(t0 + 599, ticking).is_empty(), "9 min: not yet");

        // New output resets the clock.
        let moved = |_: &str| Some("test result: ok\n".to_string());
        assert!(alert_stuck(t0 + 599, moved).is_empty());
        assert!(alert_stuck(t0 + 599 + 599, moved).is_empty(), "clock restarted at the change");
        assert_eq!(alert_stuck(t0 + 599 + 600, moved), ["a-w"]);
        assert!(alert_stuck(t0 + 599 + 1800, moved).is_empty(), "same episode: no second line");
        let lines = inbox(dir.path());
        assert_eq!(lines.lines().count(), 1, "{lines}");
        assert!(lines.contains("pane unchanged for 10 min"), "{lines}");

        // A turn that is not running (ended, waiting for a prompt) is never quiet-stuck.
        crate::state::state_append(StateKind::Agents, "a-w", &serde_json::json!({"turn": "ended"})).unwrap();
        assert!(alert_stuck(t0 + 99_999, |_| Some("other\n".into())).is_empty());
        assert!(alert_stuck(t0 + 199_999, |_| Some("other\n".into())).is_empty());
        teardown();
    }

    #[test]
    fn verdict_follows_the_alert_and_ends_when_the_worker_moves_or_leaves_working() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), "0", "10");
        let same = |_: &str| Some("building\n".to_string());
        alert_stuck(1_000, same);
        assert!(verdicts().is_empty(), "not stuck yet");
        alert_stuck(1_600, same);
        assert_eq!(verdicts().get("a-w"), Some(&1_000));
        alert_stuck(1_700, same);
        assert_eq!(verdicts().get("a-w"), Some(&1_000), "stays after the one alert");
        alert_stuck(1_800, |_| Some("test result: ok\n".to_string()));
        assert!(verdicts().is_empty(), "it moved");
        alert_stuck(2_500, |_| Some("test result: ok\n".to_string()));
        assert!(!verdicts().is_empty());
        crate::state::state_append(StateKind::Agents, "a-w", &serde_json::json!({"status": "done"})).unwrap();
        assert!(verdicts().is_empty(), "left `working`, before any tick");
        teardown();
    }

    #[test]
    fn zero_turns_each_rule_off() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), "0", "0");
        log_tools(dir.path(), &[(1, "a-w", "s"), (2, "a-w", "s"), (3, "a-w", "s"), (4, "a-w", "s"), (5, "a-w", "s")]);
        assert!(alert_stuck(10, |_| Some("x".into())).is_empty());
        assert!(alert_stuck(100_000, |_| Some("x".into())).is_empty());
        assert!(!dir.path().join("logs/stuck-tails.json").exists(), "quiet rule off keeps no clock");
        assert_eq!((stuck_repeat_calls(), stuck_quiet_mins()), (0, 0));
        std::env::set_var("CDAMUX_STUCK_REPEAT_CALLS", "3");
        assert_eq!(alert_stuck(50, |_| Some("x".into())), ["a-w"], "env value wins");
        teardown();
    }

    #[test]
    fn slow_polls_and_stale_runs_never_alert() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), "5", "20");
        // `gh pr checks --watch` re-run every ~2 min past the Bash timeout: a poll.
        let poll: Vec<_> = (0..6).map(|i| (1_000 + 120 * i, "a-w", "watch")).collect();
        log_tools(dir.path(), &poll);
        assert!(alert_stuck(1_700, |_| None).is_empty(), "mean gap 120 s > 60 s: no alert");
        std::env::set_var("CDAMUX_STUCK_REPEAT_MAX_GAP_SECS", "0");
        assert_eq!(alert_stuck(1_700, |_| None), ["a-w"], "max gap 0 counts any pace");
        std::env::set_var("CDAMUX_STUCK_REPEAT_MAX_GAP_SECS", "60");

        // A fast run whose last call is older than the quiet window: the loop ended.
        let stale: Vec<_> = (0..5).map(|i| (5_000 + i, "a-w", "old")).collect();
        log_tools(dir.path(), &stale);
        assert!(alert_stuck(5_004 + 20 * 60 + 1, |_| None).is_empty(), "stale run: no alert");

        // The same pace while still going alerts.
        let fast: Vec<_> = (0..5).map(|i| (9_000 + 10 * i, "a-w", "loop")).collect();
        log_tools(dir.path(), &fast);
        assert_eq!(alert_stuck(9_100, |_| None), ["a-w"], "fast live loop alerts");
        teardown();
    }
}

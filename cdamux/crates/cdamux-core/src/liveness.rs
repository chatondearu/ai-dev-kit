//! Unread messages and silent workers (PLAN-factory-throughput slice 1.6, ADR-018 amendment
//! 2026-12-31).
//!
//! - **Unread**: once an inbox has been due for `[orchestrator].unread_delay_mins` and
//!   nothing was read, the wake is tried once more; after the same delay again the
//!   recipient's parent gets one `error`. The message itself is never sent twice.
//! - **Idle**: a worker that is neither `done`, `error` nor `blocked`, outside a turn, on a
//!   pane quiet for `[orchestrator].idle_delay_mins`, gets its parent one `error` per status
//!   episode. A background task that died without waking its agent ends up here: cdamux does
//!   not see a client's own tasks.
//!
//! Both run inside [`crate::restore::tick_long_blocked`]. Hooks stop firing when everything
//! is quiet, so [`run_watch`] (`cdamux state watch`) keeps ticking while something can still
//! become overdue. A delay of `0` turns its rule off; with both off nothing here runs.

use crate::msg::{self, Message, WakePlan, WakePolicy};
use crate::state::{state_list, state_update, try_entity_lock, with_entity_lock, write_atomic, StateKind};
use crate::tmux::{list_panes_all, SessionPaneInfo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

/// An unread inbox is repeated after this long, and reported after twice this long.
pub const DEFAULT_UNREAD_DELAY_MINS: u32 = 10;
/// Quiet time after which a worker without `done` is reported.
pub const DEFAULT_IDLE_DELAY_MINS: u32 = 15;

/// Senders of the alerts. Not agents, so an `error` changes nobody's status.
pub const UNREAD_SENDER: &str = "cdamux-unread";
pub const IDLE_SENDER: &str = "cdamux-idle";

/// Just over the 1 min throttle of the tick the watcher calls.
const WATCH_EVERY: Duration = Duration::from_secs(61);

fn delay_secs(env: &str, cfg: impl Fn(&crate::OrchestratorConfig) -> u32, default: u32) -> u64 {
    let mins = std::env::var(env)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or_else(|| crate::load_config().map_or(default, |c| cfg(&c.orchestrator)));
    u64::from(mins) * 60
}

/// `CDAMUX_UNREAD_DELAY_MINS`, else `[orchestrator].unread_delay_mins`, else the default.
pub fn unread_delay_secs() -> u64 {
    delay_secs("CDAMUX_UNREAD_DELAY_MINS", |c| c.unread_delay_mins, DEFAULT_UNREAD_DELAY_MINS)
}

/// `CDAMUX_IDLE_DELAY_MINS`, else `[orchestrator].idle_delay_mins`, else the default.
pub fn idle_delay_secs() -> u64 {
    delay_secs("CDAMUX_IDLE_DELAY_MINS", |c| c.idle_delay_mins, DEFAULT_IDLE_DELAY_MINS)
}

/// `inbox/<id>.watch`: what was done about the lines unread since `cursor`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Watch {
    cursor: u64,
    /// When the wake was tried again.
    rewake: u64,
    alerted: bool,
}

fn watch_path(id: &str) -> Option<std::path::PathBuf> {
    Some(msg::inbox_path(id).ok()?.with_extension("watch"))
}

fn read_watch(id: &str) -> Option<Watch> {
    let w: Watch = serde_json::from_slice(&std::fs::read(watch_path(id)?).ok()?).ok()?;
    (w.cursor == msg::ack_cursor(id)).then_some(w)
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Rewake,
    /// Minutes the inbox has been due.
    Alert(u64),
}

/// Claim the next step for `id` under its watch lock, so two ticks cannot both act.
fn claim_step(id: &str, now: u64, delay: u64, policy: WakePolicy) -> Option<Step> {
    let path = watch_path(id)?;
    with_entity_lock(&path, || {
        // Cursor first: an ack that lands after it makes the stored episode stale.
        let cursor = msg::ack_cursor(id);
        let unread = msg::read_messages(id, false).map_err(|e| std::io::Error::other(e.to_string()))?;
        let Some(due) = policy.due_at(&unread) else {
            return Ok(None);
        };
        if now.saturating_sub(due) < delay {
            return Ok(None);
        }
        let (next, step) = match read_watch(id) {
            None => (Watch { cursor, rewake: now, alerted: false }, Step::Rewake),
            Some(w) if !w.alerted && now.saturating_sub(w.rewake) >= delay => {
                (Watch { alerted: true, ..w }, Step::Alert(now.saturating_sub(due) / 60))
            }
            _ => return Ok(None),
        };
        write_atomic(&path, &serde_json::to_vec(&next)?)?;
        Ok(Some(step))
    })
    .ok()
    .flatten()
}

/// Tell the parent of `about`. A recipient without a parent answers to the human: the line
/// goes to the events feed only, so it adds nothing to the inbox nobody reads.
fn alert(sender: &str, about: &str, rec: &Value, text: String) {
    match field(rec, "parent") {
        Some(parent) => {
            if let Err(e) = msg::msg_send(sender, parent, "error", &text, None, None) {
                crate::hooklog::hook_log("msg", about, "alert_failed", json!({ "why": e.to_string() }));
            }
        }
        None => {
            if let Some(id) = msg::generate_msg_id() {
                crate::events::emit_alert(&Message {
                    id,
                    ts: crate::session_registry::now_secs(),
                    from: sender.into(),
                    to: about.into(),
                    kind: "error".into(),
                    text,
                    r#ref: None,
                });
            }
        }
    }
}

/// One pass over every inbox of a live agent (`live(host, id)`: see [`own_pane`]). `wake`
/// is the single repeat. Returns the ids woken again and the ids reported.
pub fn alert_unread(now: u64, live: impl Fn(&str, &str) -> bool, wake: impl Fn(&str)) -> (Vec<String>, Vec<String>) {
    let (mut woken, mut reported) = (Vec::new(), Vec::new());
    let delay = unread_delay_secs();
    if delay == 0 {
        return (woken, reported);
    }
    let policy = WakePolicy::load();
    for (id, _, v) in state_list(StateKind::Agents) {
        if !field(&v, "host").is_some_and(|h| live(h, &id)) {
            continue;
        }
        match claim_step(&id, now, delay, policy) {
            Some(Step::Rewake) => {
                crate::hooklog::hook_log("msg", &id, "unread_rewake", json!({}));
                wake(&id);
                woken.push(id);
            }
            Some(Step::Alert(mins)) => {
                let who = field(&v, "name").unwrap_or(&id);
                let host = field(&v, "host").unwrap_or(who);
                let n = msg::unread_count(&id).unwrap_or(0);
                let turn = field(&v, "turn").map_or(String::new(), |t| format!(", turn {t}"));
                let text = format!(
                    "{who} ({id}) has {n} unread message(s), due for {mins} min, after a second wake{turn}. Check it (cdamux capture {host}); no further wake or alert."
                );
                alert(UNREAD_SENDER, &id, &v, text);
                reported.push(id);
            }
            None => {}
        }
    }
    (woken, reported)
}

/// A worker whose silence would be worth a report. Returns the start of its status episode.
fn may_go_idle(v: &Value) -> Option<u64> {
    let worker = field(v, "role") == Some("worker") && field(v, "parent").is_some();
    let settled = matches!(field(v, "status"), Some("done" | "error" | "blocked"));
    // Mid-turn silence is the stuck detector's (`stuck.rs`).
    if !worker || settled || field(v, "turn") == Some("running") {
        return None;
    }
    let since = v.get("status_ts").and_then(Value::as_u64).unwrap_or(1);
    let alerted = v.get("idle_alert_ts").and_then(Value::as_u64).unwrap_or(0);
    (alerted < since).then_some(since)
}

/// One `error` to the parent of each worker idle without `done`. `quiet(host, id)` gives
/// the seconds since the agent's session last wrote, `None` when it is gone. Returns the
/// worker ids.
pub fn alert_idle(now: u64, quiet: impl Fn(&str, &str) -> Option<u32>) -> Vec<String> {
    let mut out = Vec::new();
    let delay = idle_delay_secs();
    if delay == 0 {
        return out;
    }
    let unread_rule = unread_delay_secs() > 0;
    for (id, _, v) in state_list(StateKind::Agents) {
        let due = |v: &Value| may_go_idle(v).filter(|since| now.saturating_sub(*since) >= delay);
        let Some(secs) = field(&v, "host").and_then(|h| quiet(h, &id)).map(u64::from) else {
            continue;
        };
        // An unread inbox explains the silence and has its own alert.
        if secs < delay || due(&v).is_none() || (unread_rule && msg::unread_count(&id).unwrap_or(0) > 0) {
            continue;
        }
        let claimed = state_update(StateKind::Agents, &id, |cur| {
            let mut cur = cur?;
            due(&cur)?;
            cur.as_object_mut()?.insert("idle_alert_ts".into(), now.into());
            Some(cur)
        });
        if !matches!(claimed, Ok(true)) {
            continue;
        }
        let who = field(&v, "name").unwrap_or(&id);
        let host = field(&v, "host").unwrap_or(who);
        let status = field(&v, "status").unwrap_or("none");
        let text = format!(
            "worker {who} ({id}) is idle without done: pane quiet for {} min, status {status}. It may have stopped early, or lost a background task. Check it (cdamux capture {host}); one alert per episode.",
            secs / 60
        );
        alert(IDLE_SENDER, &id, &v, text);
        out.push(id);
    }
    out
}

fn wake_again(id: &str) {
    // Not safe to type now: the waker types the line once it is.
    if matches!(
        msg::wake_once(id, msg::wake_quiet_secs(), None),
        Ok(WakePlan::After(_) | WakePlan::TurnEnd)
    ) {
        msg::spawn_waker(id);
    }
}

/// The pane of session `host` while it is still `id`'s: a session whose `@cdamux_id` names
/// another agent was reused, and nothing may be typed into it for a stale record.
fn own_pane<'a>(panes: &'a HashMap<String, SessionPaneInfo>, host: &str, id: &str) -> Option<&'a SessionPaneInfo> {
    panes
        .get(host)
        .filter(|p| p.cdamux_id.as_deref().is_none_or(|owner| owner.is_empty() || owner == id))
}

/// Both rules on the live tmux server.
pub(crate) fn alert_live(now: u64) {
    if unread_delay_secs() == 0 && idle_delay_secs() == 0 {
        return;
    }
    let panes = list_panes_all();
    alert_unread(now, |h, id| own_pane(&panes, h, id).is_some(), wake_again);
    alert_idle(now, |h, id| own_pane(&panes, h, id).and_then(|p| p.idle_seconds));
}

/// Is there a live agent for which a later tick could still act?
fn pending(live: impl Fn(&str, &str) -> bool) -> bool {
    let (unread, idle) = (unread_delay_secs() > 0, idle_delay_secs() > 0);
    state_list(StateKind::Agents).iter().any(|(id, _, v)| {
        if !field(v, "host").is_some_and(|h| live(h, id)) {
            return false;
        }
        match unread && msg::unread_count(id).is_ok_and(|n| n > 0) {
            // The unread rule speaks for this agent, once.
            true => !read_watch(id).is_some_and(|w| w.alerted),
            false => idle && may_go_idle(v).is_some(),
        }
    })
}

fn pending_live() -> bool {
    // A removed home (a test, an uninstall) ends the watcher without recreating it.
    crate::paths::cdamux_state_dir("agents").is_some_and(|d| d.is_dir()) && {
        let panes = list_panes_all();
        pending(|h, id| own_pane(&panes, h, id).is_some())
    }
}

/// `cdamux state watch`: tick while something can still become overdue, then exit. One per
/// home (a held lock).
pub fn run_watch() -> std::io::Result<()> {
    let Some(logs) = crate::paths::cdamux_state_dir("logs") else {
        return Ok(());
    };
    while pending_live() {
        std::fs::create_dir_all(&logs)?;
        let Some(held) = try_entity_lock(&logs.join("watch"))? else {
            return Ok(());
        };
        while pending_live() {
            crate::restore::tick_long_blocked();
            std::thread::sleep(WATCH_EVERY);
        }
        // Checked again unlocked: a `kick` that found the lock taken has exited.
        drop(held);
    }
    Ok(())
}

/// Start the watcher in the background unless one holds the lock. Call it **after** the
/// write that may give it work: hooks kick on every status write.
pub fn kick() {
    if unread_delay_secs() == 0 && idle_delay_secs() == 0 {
        return;
    }
    let lock = crate::paths::cdamux_state_dir("logs").map(|d| d.join("watch"));
    let running = lock.is_some_and(|l| l.parent().is_some_and(|d| d.is_dir()) && matches!(try_entity_lock(&l), Ok(None)));
    if !running {
        msg::spawn_background(&["state", "watch"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempHome;
    use crate::state::{state_append, state_get, state_set};
    use std::cell::RefCell;
    use std::path::Path;

    const T: u64 = 1_000_000;

    fn agent(id: &str, extra: Value) {
        let mut v = json!({"id": id, "host": format!("h-{id}"), "name": id});
        if let (Some(base), Some(more)) = (v.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        state_set(StateKind::Agents, id, &v).unwrap();
    }

    fn worker(id: &str, extra: Value) {
        let mut v = json!({"role": "worker", "parent": "a-orch", "status": "idle", "status_ts": T, "turn": "ended"});
        if let (Some(base), Some(more)) = (v.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        let ts = v["status_ts"].clone();
        agent(id, v);
        // The first write of a status stamps the real clock.
        if !ts.is_null() {
            state_append(StateKind::Agents, id, &json!({ "status_ts": ts })).unwrap();
        }
    }

    fn line(to: &str, kind: &str, ts: u64) {
        msg::append_message(&Message {
            id: msg::generate_msg_id().unwrap(),
            ts,
            from: "a-orch".into(),
            to: to.into(),
            kind: kind.into(),
            text: "secret-body".into(),
            r#ref: None,
        })
        .unwrap();
    }

    fn inbox(home: &Path, id: &str) -> String {
        std::fs::read_to_string(home.join(format!("inbox/{id}.jsonl"))).unwrap_or_default()
    }

    fn pass(now: u64, woken: &RefCell<Vec<String>>) -> Vec<String> {
        alert_unread(now, |_, _| true, |id| woken.borrow_mut().push(id.into())).1
    }

    #[test]
    fn unread_is_woken_once_then_reported_once_to_the_parent() {
        TempHome::with(|home| {
            std::env::set_var("CDAMUX_UNREAD_DELAY_MINS", "10");
            agent("a-orch", json!({"role": "orchestrator"}));
            worker("a-deaf", json!({}));
            line("a-deaf", "relay", T);
            let woken = RefCell::new(Vec::new());

            assert!(pass(T + 599, &woken).is_empty() && woken.borrow().is_empty(), "not due yet");
            assert!(pass(T + 600, &woken).is_empty());
            assert_eq!(*woken.borrow(), ["a-deaf"]);
            assert!(pass(T + 1199, &woken).is_empty(), "the second delay runs from the repeat");
            assert_eq!(pass(T + 1200, &woken), ["a-deaf"]);
            assert!(pass(T + 9000, &woken).is_empty());
            // A later line neither restarts the episode nor earns a second repeat.
            line("a-deaf", "relay", T + 9000);
            assert!(pass(T + 99_000, &woken).is_empty());
            assert_eq!(woken.borrow().len(), 1);

            let parent = inbox(home, "a-orch");
            assert_eq!(parent.lines().count(), 1, "{parent}");
            assert!(parent.contains(UNREAD_SENDER) && parent.contains(r#""kind":"error""#), "{parent}");
            assert!(!parent.contains("secret-body"), "the body is not copied: {parent}");
            assert_eq!(inbox(home, "a-deaf").lines().count(), 2, "nothing resent");

            // Read, then a new unread line: a new episode.
            msg::read_messages("a-deaf", true).unwrap();
            line("a-deaf", "relay", T + 100_000);
            pass(T + 100_600, &woken);
            assert_eq!(woken.borrow().len(), 2);
            std::env::remove_var("CDAMUX_UNREAD_DELAY_MINS");
        });
    }

    #[test]
    fn unread_delay_starts_when_the_line_is_due_and_zero_is_off() {
        TempHome::with(|home| {
            std::env::set_var("CDAMUX_UNREAD_DELAY_MINS", "10");
            std::env::set_var("CDAMUX_WAKE_REPORT_SECS", "1800");
            agent("a-orch", json!({"role": "orchestrator"}));
            worker("a-w", json!({}));
            line("a-w", "report", T);
            let woken = RefCell::new(Vec::new());
            pass(T + 2399, &woken);
            assert!(woken.borrow().is_empty(), "a report is held 30 min first");
            pass(T + 2400, &woken);
            assert_eq!(woken.borrow().len(), 1);

            std::env::set_var("CDAMUX_UNREAD_DELAY_MINS", "0");
            assert!(pass(T + 99_000, &woken).is_empty());
            assert_eq!((woken.borrow().len(), inbox(home, "a-orch")), (1, String::new()));
            std::env::remove_var("CDAMUX_UNREAD_DELAY_MINS");
            std::env::remove_var("CDAMUX_WAKE_REPORT_SECS");
        });
    }

    #[test]
    fn a_recipient_without_parent_is_reported_in_the_feed_only() {
        TempHome::with(|home| {
            std::env::set_var("CDAMUX_UNREAD_DELAY_MINS", "1");
            agent("a-root", json!({"role": "orchestrator"}));
            line("a-root", "relay", T);
            let woken = RefCell::new(Vec::new());
            pass(T + 60, &woken);
            assert_eq!(pass(T + 120, &woken), ["a-root"]);
            assert_eq!(inbox(home, "a-root").lines().count(), 1, "nothing added to the unread inbox");
            let feed = std::fs::read_to_string(home.join("events.jsonl")).unwrap();
            assert!(feed.contains(UNREAD_SENDER) && feed.contains(r#""no_inbox":true"#), "{feed}");
            // The log keeps it apart: a rebuilt inbox never holds it, the feed view does.
            let snap = crate::fold::refresh(home, false);
            assert!(!serde_json::to_string(&snap).unwrap().contains(UNREAD_SENDER));
            let view = crate::fold::V1View::new(0).unwrap().poll().unwrap();
            assert!(view.iter().any(|i| i["from"] == UNREAD_SENDER && i["type"] == "msg"), "{view:?}");
            std::env::remove_var("CDAMUX_UNREAD_DELAY_MINS");
        });
    }

    #[test]
    fn idle_worker_without_done_is_reported_once_per_episode() {
        TempHome::with(|home| {
            std::env::set_var("CDAMUX_IDLE_DELAY_MINS", "15");
            agent("a-orch", json!({"role": "orchestrator"}));
            // Its background task was killed and never woke it: the turn ended, nothing follows.
            worker("a-lost", json!({}));
            // A client with no status hook at all.
            agent("a-bare", json!({"role": "worker", "parent": "a-orch"}));
            worker("a-done", json!({"status": "done"}));
            worker("a-asked", json!({"status": "blocked"}));
            worker("a-busy", json!({"status": "working", "turn": "running"}));
            let quiet = |_: &str, _: &str| Some(900);

            assert!(alert_idle(T + 900, |_, _| Some(899)).is_empty(), "pane wrote recently");
            assert!(alert_idle(T + 900, |_, _| None).is_empty(), "no pane: reaping reports that");
            let mut got = alert_idle(T + 900, quiet);
            got.sort();
            assert_eq!(got, ["a-bare", "a-lost"]);
            assert!(alert_idle(T + 9000, quiet).is_empty(), "once");
            let parent = inbox(home, "a-orch");
            assert_eq!(parent.lines().count(), 2, "{parent}");
            assert!(parent.contains(IDLE_SENDER) && parent.contains("idle without done"), "{parent}");
            let lost = state_get(StateKind::Agents, "a-lost").unwrap().unwrap();
            assert_eq!(lost["status"], "idle", "status kept");

            // It works again, then stops again: a new episode.
            state_append(StateKind::Agents, "a-lost", &json!({"status": "working"})).unwrap();
            state_append(StateKind::Agents, "a-lost", &json!({"status": "idle"})).unwrap();
            let later = crate::session_registry::now_secs() + 900;
            assert_eq!(alert_idle(later, quiet), ["a-lost"]);
            assert!(alert_idle(later + 900, quiet).is_empty());
            std::env::remove_var("CDAMUX_IDLE_DELAY_MINS");
        });
    }

    #[test]
    fn idle_waits_for_the_unread_rule_and_zero_is_off() {
        TempHome::with(|_| {
            agent("a-orch", json!({"role": "orchestrator"}));
            worker("a-w", json!({}));
            line("a-w", "relay", T);
            let quiet = |_: &str, _: &str| Some(99_000);
            assert!(alert_idle(T + 99_000, quiet).is_empty(), "the unread alert covers it");
            std::env::set_var("CDAMUX_IDLE_DELAY_MINS", "0");
            std::env::set_var("CDAMUX_UNREAD_DELAY_MINS", "0");
            assert!(alert_idle(T + 99_000, quiet).is_empty());
            assert!(!pending(|_, _| true), "both off: nothing to watch");
            std::env::remove_var("CDAMUX_IDLE_DELAY_MINS");
            std::env::remove_var("CDAMUX_UNREAD_DELAY_MINS");
        });
    }

    #[test]
    fn a_reused_session_is_not_this_agents_pane() {
        let pane = |owner: Option<&str>| {
            HashMap::from([(
                "h".to_string(),
                SessionPaneInfo { cdamux_id: owner.map(str::to_string), ..Default::default() },
            )])
        };
        assert!(own_pane(&pane(Some("a-new")), "h", "a-old").is_none());
        for owner in [Some("a-old"), Some(""), None] {
            assert!(own_pane(&pane(owner), "h", "a-old").is_some(), "{owner:?}");
        }
    }

    #[test]
    fn the_watch_file_is_archived_with_its_inbox() {
        TempHome::with(|home| {
            std::env::set_var("CDAMUX_UNREAD_DELAY_MINS", "1");
            worker("a-w", json!({"status": "done"}));
            line("a-w", "relay", T);
            pass(T + 60, &RefCell::new(Vec::new()));
            assert!(home.join("inbox/a-w.watch").is_file());
            crate::state_gc::archive_agent("a-w").unwrap();
            assert!(!home.join("inbox/a-w.watch").exists());
            std::env::remove_var("CDAMUX_UNREAD_DELAY_MINS");
        });
    }

    #[test]
    fn the_watcher_stops_when_nothing_can_become_overdue() {
        TempHome::with(|_| {
            agent("a-orch", json!({"role": "orchestrator"}));
            assert!(!pending(|_, _| true));
            worker("a-w", json!({}));
            assert!(pending(|_, _| true));
            assert!(!pending(|_, _| false), "no live pane");
            state_append(StateKind::Agents, "a-w", &json!({"status": "done"})).unwrap();
            assert!(!pending(|_, _| true));
            line("a-w", "relay", T);
            assert!(pending(|_, _| true));
            let woken = RefCell::new(Vec::new());
            pass(T + 9000, &woken);
            pass(T + 99_000, &woken);
            assert!(pending(|_, _| true), "the alert is now the parent's unread line");
            assert!(!pending(|h, _| h == "h-a-w"), "reported: nothing left to do for the worker");
        });
    }
}

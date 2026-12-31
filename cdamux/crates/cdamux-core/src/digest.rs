//! `cdamux digest` (ADR-023 rule 4, v2 ADR-029): one ≤ 1 KB read of an orchestrator's
//! workers and inbox. Reads `agents/`, `inbox/` and the task projection (no `gh`); writes
//! nothing: no ack, no reap, no record update.

use crate::msg::{ask_answered, read_inbox_all, read_messages, Message, MsgError};
use crate::session_chrome::format_age;
use crate::state::{state_list, StateKind};
use crate::task::Tasks;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::UNIX_EPOCH;

/// Output cap of `cdamux digest` (ADR-023 F10).
pub const DIGEST_MAX_BYTES: usize = 1024;

/// Ask ids named on the counts line, as the hooks' `digest_line` (`DIGEST_MAX_IDS`).
const DIGEST_MAX_IDS: usize = 5;

/// Room for the cut marker: "… " (4 bytes) + up to 4 digits + " more line(s)".
const CUT_MARKER_BYTES: usize = 24;

/// Names per `live:` line, when the live rows do not fit.
const LIVE_NAMES_PER_LINE: usize = 5;

/// Task title shown as a worker's intent.
const INTENT_CHARS: usize = 40;

/// Ask text shown on a due-ask line.
const ASK_PREVIEW_CHARS: usize = 60;

/// Tier decisions (#977) listed: the newest ones of the last day.
const DECISION_MAX: usize = 3;
const DECISION_MAX_AGE: u64 = 24 * 3600;

/// `raise <subject> · <from> -> <to> · <class> · <age>` (`rerun … · <tier> · …` when the
/// tier was kept), for the decisions `caller` recorded, oldest first.
fn decision_lines(events: &[Value], caller: &str, now: u64) -> Vec<String> {
    let mut lines: Vec<String> = events
        .iter()
        .rev()
        .filter(|e| e["type"] == "tier.decide" && e["actor"]["agent"] == caller)
        .filter_map(|e| {
            let age = now.saturating_sub(e["ts"].as_u64()? / 1000);
            let s = |k: &str| e["data"][k].as_str();
            let (subject, from, to, class) = (s("subject")?, s("from")?, s("to")?, s("class")?);
            let tier = if from == to { format!("rerun {subject} · {to}") } else { format!("raise {subject} · {from} -> {to}") };
            (age <= DECISION_MAX_AGE).then(|| format!("{tier} · {class} · {}", format_age(age)))
        })
        .take(DECISION_MAX)
        .collect();
    lines.reverse();
    lines
}

/// `inbox: <n> unread — <k> ask (<ids>), <k> error, <k> done, <k> report`: the line the
/// `UserPromptSubmit` hook injects on a human prompt (`cda-hook` `ledger.rs` `digest_line`,
/// ADR-023 rule 2); both are tested against `hooks/digest-line.cases.json`.
fn inbox_counts_line(unread: &[Message]) -> String {
    let of = |kind: &str| unread.iter().filter(|m| m.kind == kind).count();
    let asks: Vec<&str> = unread.iter().filter(|m| m.kind == "ask").map(|m| m.id.as_str()).collect();
    let ask = if asks.is_empty() {
        "0 ask".to_string()
    } else {
        let more = if asks.len() > DIGEST_MAX_IDS { " …" } else { "" };
        format!("{} ask ({}{more})", asks.len(), asks[..asks.len().min(DIGEST_MAX_IDS)].join(" "))
    };
    format!(
        "inbox: {} unread — {ask}, {} error, {} done, {} report",
        unread.len(),
        of("error"),
        of("done"),
        of("report")
    )
}

struct Worker {
    id: String,
    name: String,
    status: String,
    live: bool,
    /// Seconds since its record was last written (status / turn changes).
    age: Option<u64>,
    /// Age of the oldest message it has not read; only looked up for a live one.
    unread: Option<u64>,
    pr: Option<String>,
    /// A child orchestrator (shown as an `orch` row), not a worker (#788).
    orch: bool,
}

/// Recorded workers and child orchestrators of `caller`. A reaped or killed worker has its
/// `host` cleared (`state_finalize`): it is not a member any more and is left out.
fn caller_workers(caller: &str, live: &HashSet<String>, now: u64) -> Vec<Worker> {
    let mut rows: Vec<Worker> = state_list(StateKind::Agents)
        .into_iter()
        .filter_map(|(id, path, v)| {
            let s = |k: &str| v.get(k).and_then(Value::as_str);
            let role = s("role");
            if !matches!(role, Some("worker" | "orchestrator")) || s("parent") != Some(caller) {
                return None;
            }
            let host = s("host").filter(|h| !h.is_empty())?;
            let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let age = mtime
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| now.saturating_sub(d.as_secs()));
            let pr = v.get("pr").and_then(|p| {
                let n = p.get("number")?.as_u64()?;
                Some(match p.get("state").and_then(Value::as_str) {
                    Some(st) => format!("PR #{n} {st}"),
                    None => format!("PR #{n}"),
                })
            });
            let live = live.contains(host);
            let unread = live
                .then(|| read_messages(&id, false).ok())
                .flatten()
                .and_then(|msgs| msgs.iter().map(|m| m.ts).min())
                .map(|ts| now.saturating_sub(ts));
            Some(Worker {
                name: s("name").filter(|n| !n.is_empty()).unwrap_or(&id).to_string(),
                status: s("status").unwrap_or("-").to_string(),
                live,
                age,
                unread,
                pr,
                orch: role == Some("orchestrator"),
                id,
            })
        })
        .collect();
    // Live first: the size cap cuts from the end.
    rows.sort_by(|a, b| (!a.live, &a.name).cmp(&(!b.live, &b.name)));
    rows
}

/// `text` on one line, at most [`ASK_PREVIEW_CHARS`] characters.
pub(crate) fn preview(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = text.chars().take(ASK_PREVIEW_CHARS).collect();
    if text.chars().count() > ASK_PREVIEW_CHARS {
        out.push('…');
    }
    out
}

/// The digest of `caller` (an orchestrator agent id): the unread counts (short, with the
/// unread ask ids, so a cut never hides an ask), then due asks, then one line per live
/// worker, then the old asks and lines of dormant ones; at most [`DIGEST_MAX_BYTES`]. When
/// the live lines do not fit, they shrink and then move above the asks.
pub fn digest(caller: &str) -> Result<String, MsgError> {
    let live: HashSet<String> = crate::tmux::list_tmux_sessions()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .collect();
    digest_at(caller, &live, crate::session_registry::now_secs())
}

/// [`digest`] with the live tmux sessions and the clock (epoch seconds) given.
fn digest_at(caller: &str, live: &HashSet<String>, now: u64) -> Result<String, MsgError> {
    let workers = caller_workers(caller, live, now);
    let all = read_inbox_all(caller)?;
    let unread = read_messages(caller, false)?;
    let name_of = |from: &str| {
        workers.iter().find(|w| w.id == from).map_or_else(|| from.to_string(), |w| w.name.clone())
    };

    // Due: every unread ask, and any ask of a current worker it has not been answered.
    // Each worker's inbox is read once, not once per ask.
    let worker_inboxes: HashMap<&str, Vec<Message>> = workers
        .iter()
        .map(|w| (w.id.as_str(), read_inbox_all(&w.id).unwrap_or_default()))
        .collect();
    let asks: Vec<&Message> = all
        .iter()
        .filter(|m| {
            m.kind == "ask"
                && (unread.iter().any(|u| u.id == m.id)
                    || worker_inboxes.get(m.from.as_str()).is_some_and(|inbox| !ask_answered(m, inbox)))
        })
        .collect();
    let events = crate::log::log_dir().map(|d| crate::log::read_since(&d, 0)).unwrap_or_default();
    let tasks = Tasks::fold(&events);

    // A read, unanswered ask of a dormant worker is old news: it goes after the live rows,
    // so records left behind never push a live worker past the cap.
    let ask_line = |m: &Message| {
        format!(
            "ask {} · {} · {} · {}",
            m.id,
            name_of(&m.from),
            format_age(now.saturating_sub(m.ts)),
            preview(&m.text)
        )
    };
    let (due, stale): (Vec<&Message>, Vec<&Message>) = asks.iter().partition(|m| {
        unread.iter().any(|u| u.id == m.id) || workers.iter().any(|w| w.live && w.id == m.from)
    });
    let row = |w: &Worker, full: bool| {
        let mut line = format!(
            "{} {} · {} · {} · {}",
            if w.orch { "orch" } else { "worker" },
            w.name,
            w.status,
            if w.live { "live" } else { "dormant" },
            w.age.map_or("-".into(), format_age)
        );
        if let Some(age) = w.unread {
            line.push_str(&format!(" · unread {}", format_age(age)));
        }
        let awaiting = asks.iter().find(|m| m.from == w.id);
        if !full {
            if let Some(m) = awaiting {
                line.push_str(&format!(" · awaiting {}", m.id));
            }
            return line;
        }
        if let Some(m) = all.iter().rev().find(|m| m.from == w.id) {
            line.push_str(&format!(" · last {} {}", m.kind, format_age(now.saturating_sub(m.ts))));
        }
        // v2 (ADR-029): intent, PR and checks, cost and what the worker waits for come from
        // the task it holds; the cached `pr` of its record stays the fallback.
        let task = tasks.owned_by(&w.id);
        if let Some(t) = task {
            let intent: String = t.title.chars().take(INTENT_CHARS).collect();
            line.push_str(&format!(" · \"{intent}\""));
        }
        let task_pr = task.and_then(|t| {
            let n = t.pr?;
            Some(format!("PR #{n}{}", t.pr_state.as_deref().map_or(String::new(), |s| format!(" {s}"))))
        });
        if let Some(pr) = task_pr.as_ref().or(w.pr.as_ref()) {
            line.push_str(&format!(" · {pr}"));
        }
        if let Some(c) = task.and_then(|t| t.checks.as_deref()) {
            line.push_str(&format!(" · checks {c}"));
        }
        if let Some(c) = task.and_then(|t| t.cost) {
            line.push_str(&format!(" · ${c:.2}"));
        }
        if let Some(m) = awaiting {
            line.push_str(&format!(" · awaiting {}", m.id));
        }
        line
    };

    // One byte left for the newline the CLI prints after it.
    let max = DIGEST_MAX_BYTES - 1;
    let mut head = vec![inbox_counts_line(&unread)];
    head.extend(due.iter().map(|m| ask_line(m)));
    head.extend(decision_lines(&events, caller, now));
    if workers.is_empty() {
        head.push("workers: none".into());
    }
    let (live_workers, dormant): (Vec<&Worker>, Vec<&Worker>) = workers.iter().partition(|w| w.live);
    let mut tail: Vec<String> = stale.iter().map(|m| ask_line(m)).collect();
    tail.extend(dormant.iter().map(|w| row(w, true)));

    // Full live rows, else short ones; `cap_lines` keeps room for its marker.
    let fits = |lines: &[String], more: bool| {
        lines.join("\n").len() <= max - if more { CUT_MARKER_BYTES } else { 0 }
    };
    for full in [true, false] {
        let mut lines = head.clone();
        lines.extend(live_workers.iter().map(|w| row(w, full)));
        if fits(&lines, !tail.is_empty()) {
            lines.extend(tail);
            return Ok(cap_lines(&lines, max));
        }
    }
    // Still too long: the live workers go right after the counts line, so the cut takes
    // asks instead. Short rows if they fit there, else names only.
    let mut lines = vec![head.remove(0)];
    let mut short = lines.clone();
    short.extend(live_workers.iter().map(|w| row(w, false)));
    if fits(&short, true) {
        lines = short;
    } else {
        let names: Vec<String> = live_workers
            .iter()
            .map(|w| {
                let blocked = if w.status == "blocked" { " blocked" } else { "" };
                let unread = w.unread.map_or(String::new(), |a| format!(" unread {}", format_age(a)));
                format!("{}{blocked}{unread}", w.name)
            })
            .collect();
        lines.extend(names.chunks(LIVE_NAMES_PER_LINE).map(|c| format!("live: {}", c.join(", "))));
    }
    lines.extend(head);
    lines.extend(tail);
    Ok(cap_lines(&lines, max))
}

/// Join `lines` with newlines within `max` bytes: whole lines in order (the caller puts
/// what must survive first), then `… <n> more line(s)` for what was cut. A single line longer than the cap
/// is cut at a char boundary.
fn cap_lines(lines: &[String], max: usize) -> String {
    let full = lines.join("\n");
    if full.len() <= max {
        return full;
    }
    let budget = max.saturating_sub(CUT_MARKER_BYTES);
    let mut out = String::new();
    let mut kept = 0;
    for line in lines {
        let need = line.len() + usize::from(!out.is_empty());
        if out.len() + need > budget {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
        kept += 1;
    }
    if kept == 0 {
        let mut end = budget.min(lines[0].len());
        while !lines[0].is_char_boundary(end) {
            end -= 1;
        }
        out.push_str(&lines[0][..end]);
        kept = 1;
    }
    out.push_str(&format!("\n… {} more line(s)", lines.len() - kept));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg::append_message;
    use crate::paths::TempHome;
    use crate::state::state_set;
    use serde_json::json;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    const NOW: u64 = 1_800_000_000;

    /// Write `agents/<id>.json` and date its last write `age` seconds before `NOW`.
    fn agent(home: &Path, v: Value, age: u64) {
        let id = v["id"].as_str().unwrap().to_string();
        state_set(StateKind::Agents, &id, &v).unwrap();
        let f = fs::File::options().write(true).open(home.join(format!("agents/{id}.json"))).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(NOW - age)).unwrap();
    }

    fn msg(id: &str, from: &str, to: &str, kind: &str, age: u64, text: &str, r#ref: Option<&str>) {
        append_message(&Message {
            id: id.into(),
            ts: NOW - age,
            from: from.into(),
            to: to.into(),
            kind: kind.into(),
            text: text.into(),
            r#ref: r#ref.map(str::to_string),
        })
        .unwrap();
    }

    fn worker(id: &str, name: &str, host: &str, status: &str) -> Value {
        json!({"id": id, "name": name, "host": host, "role": "worker", "parent": "a-orch1", "status": status})
    }

    fn live(hosts: &[&str]) -> HashSet<String> {
        hosts.iter().map(|h| h.to_string()).collect()
    }

    /// Golden output on a fixture home, and F4: a live and a dormant worker are listed
    /// with age and liveness; a reaped one (host cleared) and another orchestrator's
    /// worker are not.
    #[test]
    fn golden_fixture_home() {
        TempHome::with(|home| {
            agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
            let mut fix = worker("a-w1", "fix-api", "fix-api", "working");
            fix["pr"] = json!({"number": 12, "url": "https://github.com/o/r/pull/12", "state": "OPEN"});
            agent(home, fix, 180);
            agent(home, worker("a-w2", "docs", "docs", "idle"), 7200);
            agent(home, json!({"id": "a-w3", "name": "old", "host": "", "role": "worker", "parent": "a-orch1", "status": "error"}), 60);
            agent(home, json!({"id": "a-x1", "name": "other", "host": "other", "role": "worker", "parent": "a-orch2", "status": "working"}), 60);

            // Read (acked) lines: an answered ask (not due), a done, an open ask (due).
            msg("m-a0", "a-w2", "a-orch1", "ask", 5000, "old question", None);
            msg("m-n0", "a-orch1", "a-w2", "answer", 4900, "yes", Some("m-a0"));
            msg("m-d1", "a-w2", "a-orch1", "done", 3900, "PR none · docs updated", None);
            msg("m-a2", "a-w2", "a-orch1", "ask", 600, "ready for review?", None);
            let acked = fs::read_to_string(home.join("inbox/a-orch1.jsonl")).unwrap().len();
            fs::write(home.join("inbox/a-orch1.cursor"), format!("{acked}\n")).unwrap();
            // Unread lines: an ask (due) and a report from the reaped worker.
            msg("m-a1", "a-w1", "a-orch1", "ask", 120, "which base\nbranch: main or release?", None);
            msg("m-r1", "a-w3", "a-orch1", "report", 90, "phase 1", None);

            let out = digest_at("a-orch1", &live(&["fix-api", "c-orch"]), NOW).unwrap();
            assert_eq!(
                out,
                "inbox: 2 unread — 1 ask (m-a1), 0 error, 0 done, 1 report\n\
                 ask m-a1 · fix-api · 2m · which base branch: main or release?\n\
                 worker fix-api · working · live · 3m · last ask 2m · PR #12 OPEN · awaiting m-a1\n\
                 ask m-a2 · docs · 10m · ready for review?\n\
                 worker docs · idle · dormant · 2h · last ask 10m · awaiting m-a2",
                "got:\n{out}"
            );
            // Writes nothing: no ack, no record change.
            assert_eq!(fs::read_to_string(home.join("inbox/a-orch1.cursor")).unwrap(), format!("{acked}\n"));
            assert!(!home.join("inbox/a-w2.cursor").exists());
            assert_eq!(state_list(StateKind::Agents).iter().find(|(id, ..)| id == "a-w3").unwrap().2["host"], "");
        });
    }

    /// v2: a worker's intent, PR, checks and cost come from the task it holds.
    #[test]
    fn worker_row_reads_its_task() {
        use crate::task::{claim, create, update, NewTask};
        TempHome::with(|home| {
            agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
            agent(home, worker("a-w1", "fix-api", "fix-api", "working"), 60);
            let id = create(NewTask { title: "Fix the API pagination".into(), ..Default::default() }).unwrap();
            claim(&id, "a-w1", 600).unwrap();
            let f = json!({"pr": 12, "pr_state": "OPEN", "checks": "green", "cost": 0.4237});
            update(&id, f.as_object().unwrap().clone()).unwrap();
            let out = digest_at("a-orch1", &live(&["fix-api"]), NOW).unwrap();
            assert!(
                out.ends_with("· \"Fix the API pagination\" · PR #12 OPEN · checks green · $0.42"),
                "got:\n{out}"
            );
        });
    }

    /// #788: a child orchestrator is an `orch` row and its unanswered ask is due.
    #[test]
    fn child_orchestrator_row_and_due_ask() {
        TempHome::with(|home| {
            agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
            agent(home, json!({"id": "a-c1", "name": "proj", "host": "proj", "role": "orchestrator", "parent": "a-orch1", "status": "idle"}), 60);
            agent(home, json!({"id": "a-c2", "name": "alien", "host": "alien", "role": "orchestrator", "parent": "a-orch2", "status": "idle"}), 60);
            msg("m-a1", "a-c1", "a-orch1", "ask", 30, "merge now?", None);
            let out = digest_at("a-orch1", &live(&["proj"]), NOW).unwrap();
            assert!(out.contains("ask m-a1 · proj · 30s · merge now?"), "{out}");
            assert!(out.contains("orch proj · idle · live · 1m · last ask 30s · awaiting m-a1"), "{out}");
            assert!(!out.contains("alien"), "{out}");
        });
    }

    #[test]
    fn empty_caller() {
        TempHome::with(|_| {
            assert_eq!(digest_at("a-orch1", &live(&[]), NOW).unwrap(), "inbox: 0 unread — 0 ask, 0 error, 0 done, 0 report\nworkers: none");
        });
    }

    /// F10: never more than 1 KB; when cut, the counts line and due asks stay and the
    /// workers go.
    #[test]
    fn size_cap_keeps_due_asks_first() {
        TempHome::with(|home| {
            agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
            for i in 0..40 {
                agent(home, worker(&format!("a-w{i:02}"), &format!("worker-with-a-long-name-{i:02}"), &format!("h{i}"), "working"), 60);
            }
            msg("m-a1", "a-w39", "a-orch1", "ask", 30, "first due ask", None);
            msg("m-a2", "a-w00", "a-orch1", "ask", 20, "second due ask", None);
            let out = digest_at("a-orch1", &live(&[]), NOW).unwrap();
            assert!(out.len() <= DIGEST_MAX_BYTES, "{} bytes:\n{out}", out.len());
            let lines: Vec<&str> = out.lines().collect();
            assert!(lines[0].starts_with("inbox: 2 unread — 2 ask (m-a1 m-a2)"), "{out}");
            assert!(lines[1].starts_with("ask m-a1 · worker-with-a-long-name-39"), "{out}");
            assert!(lines[2].starts_with("ask m-a2 "), "{out}");
            assert!(lines.last().unwrap().starts_with("… ") && out.ends_with("more line(s)"), "{out}");
        });
    }

    /// 30 records left behind, each with an unanswered ask, never hide a live worker, and
    /// each live worker shows the age of its oldest unread message.
    #[test]
    fn old_records_never_hide_a_live_worker() {
        TempHome::with(|home| {
            agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
            for i in 0..30 {
                let id = format!("a-old{i:02}");
                agent(home, worker(&id, &format!("aaa-old-worker-{i:02}"), &format!("gone{i}"), "idle"), 90_000);
                msg(&format!("m-o{i:02}"), &id, "a-orch1", "ask", 80_000, "an old question", None);
            }
            let read = fs::read_to_string(home.join("inbox/a-orch1.jsonl")).unwrap().len();
            fs::write(home.join("inbox/a-orch1.cursor"), format!("{read}\n")).unwrap();
            let hosts: Vec<String> = (0..3).map(|i| format!("zz{i}")).collect();
            for (i, h) in hosts.iter().enumerate() {
                agent(home, worker(&format!("a-live{i}"), h, h, "working"), 60);
            }
            msg("m-u2", "a-orch1", "a-live0", "relay", 120, "newer", None);
            msg("m-u1", "a-orch1", "a-live0", "relay", 720, "older", None);
            let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
            let out = digest_at("a-orch1", &live(&hosts), NOW).unwrap();
            assert!(out.len() < DIGEST_MAX_BYTES, "{} bytes:\n{out}", out.len());
            assert!(out.contains("worker zz0 · working · live · 1m · unread 12m"), "{out}");
            assert!(out.contains("worker zz1 · working · live · 1m\n"), "{out}");
            assert!(out.contains("worker zz2 · working · live · 1m\n"), "{out}");
        });
    }

    /// Live rows shrink, then turn into name lists, rather than drop a worker.
    #[test]
    fn crowded_live_workers_are_all_shown() {
        for (count, shape) in [(15, "worker w00-"), (30, "live: w00-")] {
            TempHome::with(|home| {
                agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
                let names: Vec<String> = (0..count).map(|i| format!("w{i:02}-fix-the-api")).collect();
                for (i, n) in names.iter().enumerate() {
                    let mut w = worker(&format!("a-w{i:02}"), n, n, "working");
                    w["pr"] = json!({"number": 1000 + i, "state": "OPEN"});
                    agent(home, w, 60);
                }
                msg("m-u1", "a-orch1", "a-w00", "relay", 300, "hello", None);
                let hosts: Vec<&str> = names.iter().map(String::as_str).collect();
                let out = digest_at("a-orch1", &live(&hosts), NOW).unwrap();
                assert!(out.len() < DIGEST_MAX_BYTES, "{} bytes:\n{out}", out.len());
                assert!(names.iter().all(|n| out.contains(n.as_str())), "{out}");
                assert!(out.contains(shape) && out.contains("unread 5m"), "{out}");
                assert!(!out.contains("PR #"), "full rows do not fit: {out}");
            });
        }
    }

    /// Long due asks are cut before a live worker loses its status.
    #[test]
    fn long_asks_do_not_reduce_live_rows_to_names() {
        TempHome::with(|home| {
            agent(home, json!({"id": "a-orch1", "host": "c-orch", "role": "orchestrator"}), 0);
            agent(home, worker("a-w1", "fix-api", "fix-api", "blocked"), 60);
            for i in 0..12 {
                msg(&format!("m-a{i:02}"), "a-w1", "a-orch1", "ask", 30, &format!("{i} {}", "x".repeat(80)), None);
            }
            let out = digest_at("a-orch1", &live(&["fix-api"]), NOW).unwrap();
            assert!(out.len() < DIGEST_MAX_BYTES, "{out}");
            assert_eq!(out.lines().nth(1), Some("worker fix-api · blocked · live · 1m · awaiting m-a00"), "{out}");
            assert!(out.contains("\nask m-a00 · fix-api"), "{out}");
        });
    }

    /// A record whose name is empty is shown by its id, never as a blank row.
    #[test]
    fn nameless_record_is_shown_by_id() {
        TempHome::with(|home| {
            agent(home, worker("a-nn", "", "gone", "idle"), 60);
            let out = digest_at("a-orch1", &live(&[]), NOW).unwrap();
            assert!(out.contains("worker a-nn · idle · dormant"), "{out}");
        });
    }

    #[test]
    fn cap_lines_cuts_an_oversized_first_line() {
        let out = cap_lines(&["é".repeat(600), "b".into()], 100);
        assert!(out.len() <= 100, "{}", out.len());
        assert!(out.ends_with("\n… 1 more line(s)"), "{out}");
        assert_eq!(cap_lines(&["a".into(), "b".into()], 100), "a\nb");
    }

    #[test]
    fn a_raise_is_listed_with_its_class_for_its_parent_only() {
        TempHome::with(|_| {
            crate::escalation::decide("kit#1", "medium", "capability", Some("a-orch1")).unwrap();
            crate::escalation::decide("kit#2", "medium", "spec", Some("a-orch2")).unwrap();
            let now = crate::session_registry::now_secs();
            let out = digest_at("a-orch1", &live(&[]), now).unwrap();
            assert!(out.contains("\nraise kit#1 · medium -> large · capability · "), "{out}");
            assert!(!out.contains("kit#2"), "{out}");
            let later = digest_at("a-orch1", &live(&[]), now + DECISION_MAX_AGE + 1).unwrap();
            assert!(!later.contains("kit#1"), "{later}");
        });
    }

    /// The same cases `cda-hook` runs through `ledger.rs` `digest_line`: the counts
    /// line here and the hook's line cannot drift apart.
    #[test]
    fn counts_line_matches_the_hook_format() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../hooks/digest-line.cases.json")).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let msgs: Vec<Message> = case["msgs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| Message {
                    id: p[0].as_str().unwrap().into(),
                    ts: 0,
                    from: "a-w1".into(),
                    to: "a-orch1".into(),
                    kind: p[1].as_str().unwrap().into(),
                    text: String::new(),
                    r#ref: None,
                })
                .collect();
            assert_eq!(inbox_counts_line(&msgs), case["line"].as_str().unwrap());
        }
    }
}

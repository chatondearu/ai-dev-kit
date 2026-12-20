//! Steer of a run (ADR-031, slice 7 of #679): `cdamux task steer` appends `task.steer`, the
//! run loop consumes it at the point `lib/graph.sh` reads the `.steer` file today. The log is
//! append-only, so "consumed" is a `task.steer.ack` event (`consumed_by`), one per steer
//! under an `idem` key: a retried read never consumes twice. The `.orch/run/<wid>.steer`
//! file keeps working through [`shim_scan`].

use crate::log::{self, NewEvent};
use serde_json::json;
use std::io;
use std::path::Path;

/// A correction is cut to this many bytes (on a char boundary).
pub const MAX_CORRECTION_BYTES: usize = 2048;
/// Loop rc of an agent stopped by a steer (kept for the shim).
pub const RC_STEERED: i32 = 7;
/// Run rc of a second steer.
pub const RC_STEERED_TWICE: i32 = 4;
pub const STEERED_TWICE_REASON: &str = "steered twice; parent decides";
/// `agent.exit.class` of an agent stopped by a steer.
pub const EXIT_CLASS: &str = "steered";
/// `consumed_by` of a steer written outside the implement/fix window.
pub const DROPPED: &str = "dropped";

const SEAL_BYTES: u64 = 8 * 1024 * 1024;

/// A `task.steer` event no run has consumed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steer {
    /// Id of the `task.steer` event.
    pub id: String,
    pub seq: u64,
    pub text: String,
}

/// Only an implement or fix agent reads steers (ADR-024 §6).
pub fn in_window(phase: &str) -> bool {
    matches!(phase, "implement" | "fix")
}

/// Unconsumed steers of `task` with `seq` after `since`, oldest first. The loop passes the
/// last `seq` it saw, so a poll does not re-read the whole log.
pub fn pending_at(dir: &Path, task: &str, since: u64) -> Vec<Steer> {
    let events = log::read_since(dir, since);
    let acked: Vec<&str> = events
        .iter()
        .filter(|v| v["type"] == "task.steer.ack")
        .filter_map(|v| v["data"]["steer"].as_str())
        .collect();
    events
        .iter()
        .filter(|v| v["type"] == "task.steer" && v["task"].as_str() == Some(task))
        .filter_map(|v| {
            let id = v["id"].as_str()?;
            let text = v["data"]["text"].as_str()?;
            (!acked.contains(&id)).then(|| Steer { id: id.into(), seq: v["seq"].as_u64().unwrap_or(0), text: text.into() })
        })
        .collect()
}

/// Mark `steer` consumed by `by` (a run id, or [`DROPPED`]). `false` when it already was.
pub fn consume_at(dir: &Path, task: &str, steer: &Steer, by: &str) -> io::Result<bool> {
    let mut ev = NewEvent::new("task.steer.ack", json!({ "steer": steer.id, "consumed_by": by }))
        .client("cdamux")
        .idem(format!("task.steer.ack:{}", steer.id));
    ev.task = Some(task.to_string());
    Ok(!log::append_at(dir, ev, log::now_millis(), SEAL_BYTES)?.duplicate)
}

/// Poll of the loop while an implement/fix agent runs: consume the oldest pending steer of
/// `task` and return its text. Anything newer stays pending; the loop's second steer stops
/// the run rather than being ignored.
pub fn take_at(dir: &Path, task: &str, run: &str, since: u64) -> Option<String> {
    pending_at(dir, task, since).into_iter().find_map(|s| consume_at(dir, task, &s, run).ok()?.then_some(s.text))
}

/// Drop every pending steer of `task` (`consumed_by: dropped`). The loop calls it before any
/// agent starts and after the window closes, so a steer written during verify, grounding or
/// review cannot hit a relaunch of the same worker id. Returns how many were dropped.
pub fn drop_pending_at(dir: &Path, task: &str, since: u64) -> usize {
    pending_at(dir, task, since).iter().filter(|s| consume_at(dir, task, s, DROPPED).unwrap_or(false)).count()
}

/// What the loop does with a consumed steer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Relaunch the agent at the same tier with this prompt; not an iteration.
    Relaunch { prompt: String },
    /// Stop the run: `(reason, rc)`.
    Stop { reason: &'static str, rc: i32 },
}

/// Once per run: the first steer relaunches, the second stops the run.
#[derive(Debug, Default)]
pub struct SteerBudget {
    used: u32,
}

impl SteerBudget {
    pub fn apply(&mut self, prompt: &str, text: &str) -> Decision {
        if self.used >= 1 {
            return Decision::Stop { reason: STEERED_TWICE_REASON, rc: RC_STEERED_TWICE };
        }
        self.used += 1;
        Decision::Relaunch { prompt: with_correction(prompt, text) }
    }
}

/// `prompt` plus a `## Correction` section, as `lib/graph.sh` appends it.
pub fn with_correction(prompt: &str, text: &str) -> String {
    let mut end = text.len().min(MAX_CORRECTION_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{prompt}\n\n## Correction\n{}\n", &text[..end])
}

/// Turn each new `<run_dir>/<wid>.steer` file into a `task.steer` event and remove it.
/// `resolve` maps a worker id to its task id (a file of an unknown worker is left alone).
/// An empty file is ignored, as in bash. The event carries an `idem` key built from the
/// file name, size and mtime, so a crash between the append and the removal does not steer
/// twice. Returns the number of files turned into events.
pub fn shim_scan(run_dir: &Path, resolve: &dyn Fn(&str) -> Option<String>) -> usize {
    log::log_dir().map_or(0, |dir| shim_scan_at(&dir, run_dir, resolve))
}

pub fn shim_scan_at(dir: &Path, run_dir: &Path, resolve: &dyn Fn(&str) -> Option<String>) -> usize {
    let Ok(rd) = std::fs::read_dir(run_dir) else { return 0 };
    let mut n = 0;
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(wid) = path.file_name().and_then(|f| f.to_str()).and_then(|f| f.strip_suffix(".steer")) else { continue };
        let Some(task) = resolve(wid) else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if meta.len() == 0 || text.trim().is_empty() {
            continue;
        }
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        let mut ev = NewEvent::new("task.steer", json!({ "id": task, "text": text.trim_end(), "via": "file" }))
            .client("cdamux")
            .idem(format!("steer-file:{wid}:{}:{mtime}", meta.len()));
        ev.task = Some(task);
        if log::append_at(dir, ev, log::now_millis(), SEAL_BYTES).is_ok() {
            let _ = std::fs::remove_file(&path);
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steer_at(dir: &Path, task: &str, text: &str) {
        let mut ev = NewEvent::new("task.steer", json!({ "id": task, "text": text }));
        ev.task = Some(task.into());
        log::append_at(dir, ev, log::now_millis(), SEAL_BYTES).unwrap();
    }

    #[test]
    fn steer_during_implement_is_consumed_once_with_consumed_by() {
        let d = tempfile::tempdir().unwrap();
        steer_at(d.path(), "T1", "use the other API");
        steer_at(d.path(), "T2", "not mine");
        assert_eq!(take_at(d.path(), "T1", "run-1", 0).as_deref(), Some("use the other API"));
        assert_eq!(take_at(d.path(), "T1", "run-1", 0), None, "a retried read consumes nothing");
        let ack = log::read_since(d.path(), 0).into_iter().find(|v| v["type"] == "task.steer.ack").unwrap();
        assert_eq!(ack["data"]["consumed_by"], "run-1");
        assert_eq!(pending_at(d.path(), "T2", 0).len(), 1);
    }

    #[test]
    fn steer_outside_the_window_is_dropped() {
        assert!(in_window("implement") && in_window("fix"));
        assert!(!in_window("verify") && !in_window("review"));
        let d = tempfile::tempdir().unwrap();
        steer_at(d.path(), "T1", "late");
        assert_eq!(drop_pending_at(d.path(), "T1", 0), 1);
        assert_eq!(take_at(d.path(), "T1", "run-1", 0), None, "the relaunch does not see it");
        let ack = log::read_since(d.path(), 0).into_iter().find(|v| v["type"] == "task.steer.ack").unwrap();
        assert_eq!(ack["data"]["consumed_by"], DROPPED);
    }

    #[test]
    fn first_steer_relaunches_second_stops_the_run() {
        let mut b = SteerBudget::default();
        let Decision::Relaunch { prompt } = b.apply("base", "fix X") else { panic!("relaunch") };
        assert_eq!(prompt, "base\n\n## Correction\nfix X\n");
        assert_eq!(b.apply("base", "again"), Decision::Stop { reason: "steered twice; parent decides", rc: 4 });
    }

    #[test]
    fn correction_is_cut_at_2_kib_on_a_char_boundary() {
        let text = "é".repeat(2000);
        let p = with_correction("", &text);
        let body = p.trim_start_matches("\n\n## Correction\n").trim_end();
        assert!(body.len() <= MAX_CORRECTION_BYTES && body.chars().all(|c| c == 'é'));
    }

    #[test]
    fn steer_file_becomes_one_event_and_disappears() {
        let d = tempfile::tempdir().unwrap();
        let run = d.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("w1.steer"), "change course\n").unwrap();
        std::fs::write(run.join("w2.steer"), "").unwrap();
        std::fs::write(run.join("w3.steer"), "unknown worker").unwrap();
        let resolve = |w: &str| (w != "w3").then(|| format!("task-{w}"));
        assert_eq!(shim_scan_at(&d.path().join("log"), &run, &resolve), 1);
        assert_eq!(shim_scan_at(&d.path().join("log"), &run, &resolve), 0);
        assert!(!run.join("w1.steer").exists() && run.join("w3.steer").exists());
        let p = pending_at(&d.path().join("log"), "task-w1", 0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text, "change course");
    }
}

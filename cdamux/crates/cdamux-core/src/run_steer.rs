//! Steer of a run (ADR-031, slice 7 of #679): `cdamux task steer` appends `task.steer`, the
//! run loop consumes it at the point `lib/graph.sh` reads the `.steer` file today. The log is
//! append-only, so "consumed" is a `task.steer.ack` event (`consumed_by`), one per steer
//! under an `idem` key: a retried read never consumes twice. The `.orch/run/<wid>.steer`
//! file keeps working through [`shim_scan`].

use crate::log::{self, NewEvent};
use crate::run_loop::AgentEnd;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Path, PathBuf};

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

/// Where the steers of a run are read: the event log of `task`, and the
/// `.orch/run/<wid>.steer` shim of worker `wid`.
#[derive(Debug, Clone)]
pub struct Target {
    pub dir: PathBuf,
    pub task: String,
    pub run: String,
    pub run_dir: PathBuf,
    pub wid: String,
}

/// Steer state of one run, shared by every agent hop of it: the first steer relaunches the
/// agent with a correction, the second stops the run.
#[derive(Default)]
pub struct Steering {
    budget: RefCell<SteerBudget>,
    twice: Cell<bool>,
}

/// An agent hop: gets the prompt to run and the interrupt to poll.
pub type AgentFn<'a> = &'a dyn Fn(&Path, &dyn Fn() -> bool) -> AgentEnd;

impl Steering {
    /// A second steer stopped the run (rc [`RC_STEERED_TWICE`]).
    pub fn stopped(&self) -> bool {
        self.twice.get()
    }

    /// One agent hop with steers (ADR-031 §4). `steered(rc)` runs when a steer ended an agent,
    /// `relaunched()` when it is started again with the correction. Without a `target` the hop
    /// runs once, as before. `prompt` holds the prompt to run and keeps a corrected one.
    pub fn hop(&self, target: Option<&Target>, wt: &Path, prompt: &RefCell<PathBuf>, agent: AgentFn, steered: &dyn Fn(i32), relaunched: &dyn Fn()) -> AgentEnd {
        let since = target.map_or(0, |t| log::last_seq(&t.dir));
        // The `.orch/run/<wid>.steer` shim.
        let scan = || {
            if let Some(t) = target {
                shim_scan_at(&t.dir, &t.run_dir, &|wid| (wid == t.wid).then(|| t.task.clone()));
            }
        };
        // Scanned first, so a file written outside a hop is dropped with the other steers.
        scan();
        if let Some(t) = target {
            drop_pending_at(&t.dir, &t.task, 0);
        }
        let pending: RefCell<Option<String>> = RefCell::default();
        let poll = || {
            if pending.borrow().is_some() {
                return true;
            }
            scan();
            let text = target.and_then(|t| take_at(&t.dir, &t.task, &t.run, since));
            text.map(|t| *pending.borrow_mut() = Some(t)).is_some()
        };
        loop {
            let cur = prompt.borrow().clone();
            let end = agent(&cur, &poll);
            let Some(text) = pending.borrow_mut().take() else { return end };
            steered(end.rc);
            let base = std::fs::read_to_string(&cur).unwrap_or_default();
            let decision = self.budget.borrow_mut().apply(&base, &text);
            match decision {
                Decision::Relaunch { prompt: corrected } => {
                    let next = wt.join(".orch/steer-prompt.md");
                    let written = std::fs::create_dir_all(wt.join(".orch")).and_then(|()| std::fs::write(&next, corrected));
                    if written.is_err() {
                        return AgentEnd { rc: 1, agent_ok: false, silent: None, refused: None };
                    }
                    *prompt.borrow_mut() = next;
                    relaunched();
                }
                Decision::Stop { rc, .. } => {
                    self.twice.set(true);
                    return AgentEnd { rc, agent_ok: false, silent: None, refused: None };
                }
            }
        }
    }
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
    fn a_ship_fix_hop_relaunches_once_and_stops_on_the_second_steer() {
        let d = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        let prompt_file = wt.path().join("fix-prompt.md");
        std::fs::write(&prompt_file, "base").unwrap();
        let target = Target { dir: d.path().join("log"), task: "T1".into(), run: "run-1".into(), run_dir: d.path().join("run"), wid: "1".into() };
        let launches = Cell::new(0);
        let relaunched = Cell::new(0);
        let agent = |_: &Path, poll: &dyn Fn() -> bool| {
            launches.set(launches.get() + 1);
            // Every launch is steered while it runs.
            steer_at(&target.dir, "T1", &format!("correction {}", launches.get()));
            assert!(poll());
            AgentEnd { rc: 143, agent_ok: false, silent: None, refused: None }
        };
        let s = Steering::default();
        let end = s.hop(Some(&target), wt.path(), &RefCell::new(prompt_file), &agent, &|_| {}, &|| relaunched.set(relaunched.get() + 1));
        assert_eq!((launches.get(), relaunched.get()), (2, 1), "one relaunch");
        assert_eq!(end.rc, 4);
        assert!(s.stopped());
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

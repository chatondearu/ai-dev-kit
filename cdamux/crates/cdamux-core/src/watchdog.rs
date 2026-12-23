//! One silent-worker detector (PLAN-679 slice 8, ADR-020 superseded in part for `cdamux
//! run`): the port of `orch_graph_watch_agent` in `lib/graph.sh`, shared with `stuck.rs`.
//!
//! Three activity signals, any one resets the clock: a `tool.call` event of the run or
//! agent, log or pane bytes, and a file edited in the worktree. A print-mode worker with an
//! empty log is not silent while it edits (#522, #669, #709). One table of thresholds
//! ([`silent_ms`]) serves the run loop (implement/fix) and the interactive stuck rule.

use crate::{load_config, log, stuck};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant, SystemTime};

/// Loop rc when the watchdog stopped the agent (ADR-020).
pub const RC_SILENT: i32 = 6;
/// Matches the 2026-12-03 run that wrote no log bytes for ~45 min.
pub const DEFAULT_SILENT_SECS: u32 = 900;

/// `[run.watchdog]`, seconds per phase. Verify has no row: it is not watched, and a heavy
/// slot wait pauses the clock instead of spending it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogConfig {
    #[serde(default = "default_secs")]
    pub implement_secs: u32,
    #[serde(default = "default_secs")]
    pub fix_secs: u32,
}

fn default_secs() -> u32 {
    DEFAULT_SILENT_SECS
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self { implement_secs: DEFAULT_SILENT_SECS, fix_secs: DEFAULT_SILENT_SECS }
    }
}

/// `[run]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunConfig {
    #[serde(default)]
    pub watchdog: WatchdogConfig,
}

impl RunConfig {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Implement,
    Fix,
    /// A worker in its own pane (`stuck.rs`): `[orchestrator].stuck_quiet_mins`.
    Interactive,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Implement => "implement",
            Self::Fix => "fix",
            Self::Interactive => "interactive",
        }
    }
}

/// `ORCH_SILENT_GRAPH_SECS` (a fraction in tests); anything but a positive number is unset.
fn env_secs() -> Option<f64> {
    let s = std::env::var("ORCH_SILENT_GRAPH_SECS").ok()?;
    let s = s.trim();
    let ok = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.') && s.matches('.').count() <= 1;
    ok.then(|| s.parse().ok()).flatten()
}

/// The threshold table: silence bound of `phase` in ms, `None` when the rule is off.
/// Run phases: `ORCH_SILENT_GRAPH_SECS`, else `[run.watchdog]`. Interactive: the quiet
/// minutes of the stuck rule. `0` seconds is the shortest bound (1 ms), as in bash.
pub fn silent_ms(phase: Phase) -> Option<u64> {
    let secs = match phase {
        Phase::Interactive => {
            let mins = stuck::stuck_quiet_mins();
            return (mins > 0).then(|| u64::from(mins) * 60_000);
        }
        Phase::Implement | Phase::Fix => env_secs().unwrap_or_else(|| {
            let w = load_config().map(|c| c.run.watchdog).unwrap_or_default();
            f64::from(if phase == Phase::Fix { w.fix_secs } else { w.implement_secs })
        }),
    };
    Some(((secs * 1000.0 + 0.5) as u64).max(1))
}

/// What one poll measured. Counters only grow; a shrink (trimmed pane history) is the new
/// baseline, so the next byte still counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signals {
    pub log_bytes: u64,
    pub pane_bytes: u64,
    pub tool_calls: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Alive,
    Silent,
}

/// The silence clock. Pure: the caller feeds it time and samples.
pub struct Detector {
    bound_ms: u64,
    start_ms: u64,
    last: Signals,
}

impl Detector {
    pub fn new(bound_ms: u64, now_ms: u64, base: Signals) -> Self {
        Self { bound_ms, start_ms: now_ms, last: base }
    }

    /// One poll. Growth of any signal restarts the clock; so does `paused` (queued on the
    /// heavy lock, #637). At expiry `edited` is asked once (a worktree walk is costly):
    /// an edit also restarts the clock.
    pub fn poll(&mut self, now_ms: u64, s: Signals, paused: bool, edited: impl FnOnce() -> bool) -> Verdict {
        let l = self.last;
        if s.log_bytes > l.log_bytes || s.pane_bytes > l.pane_bytes || s.tool_calls > l.tool_calls || paused {
            self.start_ms = now_ms;
        }
        self.last = s;
        if now_ms.saturating_sub(self.start_ms) < self.bound_ms {
            return Verdict::Alive;
        }
        if edited() {
            self.start_ms = now_ms;
            return Verdict::Alive;
        }
        Verdict::Silent
    }
}

/// True when a file under `wt` changed after `*mark`, then moves the mark to now.
pub fn worktree_active(wt: &Path, mark: &mut SystemTime) -> bool {
    const SKIP: [&str; 6] = [".git", "node_modules", "target", "dist", ".nuxt", ".venv"];
    fn hit(dir: &Path, mark: SystemTime) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        rd.flatten().any(|e| {
            let Ok(t) = e.file_type() else { return false };
            if t.is_dir() {
                !SKIP.iter().any(|s| e.file_name() == *s) && hit(&e.path(), mark)
            } else {
                t.is_file() && e.metadata().and_then(|m| m.modified()).is_ok_and(|m| m > mark)
            }
        })
    }
    let now = SystemTime::now();
    let active = hit(wt, *mark);
    if active {
        *mark = now;
    }
    active
}

/// `tool.call` events of one run (else one agent, else any) appended since construction.
struct ToolCalls<'a> {
    dir: &'a Path,
    seen: u64,
    n: u64,
    run: Option<&'a str>,
    agent: Option<&'a str>,
}

impl<'a> ToolCalls<'a> {
    fn new(dir: &'a Path, run: Option<&'a str>, agent: Option<&'a str>) -> Self {
        Self { dir, seen: log::last_seq(dir), n: 0, run, agent }
    }

    /// Reads the log only when its last `seq` moved.
    fn count(&mut self) -> u64 {
        let last = log::last_seq(self.dir);
        if last > self.seen {
            self.n += log::read_since(self.dir, self.seen)
                .iter()
                .filter(|v| v["type"] == "tool.call")
                .filter(|v| self.run.map_or(true, |r| v["run"] == r))
                .filter(|v| self.run.is_some() || self.agent.map_or(true, |a| v["actor"]["agent"] == a))
                .count() as u64;
            self.seen = last;
        }
        self.n
    }
}

/// Where an implement/fix hop is watched.
pub struct Watch<'a> {
    pub bound_ms: u64,
    pub worktree: &'a Path,
    /// `.orch/run/<worker id>.log`.
    pub log: &'a Path,
    /// Event log dir (`log::log_dir`); `None` leaves the `tool.call` signal out.
    pub events: Option<&'a Path>,
    pub run: Option<&'a str>,
    pub agent: Option<&'a str>,
    /// Pane bytes (tmux history + visible text); `|| 0` without a pane.
    pub pane: &'a dyn Fn() -> u64,
    /// `heavy::clock_paused` in production.
    pub paused: &'a dyn Fn() -> bool,
    /// Asked every poll: `true` stops the agent ([`Watched::Interrupted`]), e.g. a steer.
    pub interrupt: &'a dyn Fn() -> bool,
}

/// How a watched hop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watched {
    Exited(i32),
    /// The watchdog stopped the agent.
    Silent,
    /// `Watch::interrupt` stopped the agent.
    Interrupted,
}

fn children(pid: u32) -> Vec<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_else(|_| {
        std::process::Command::new("pgrep")
            .args(["-P", &pid.to_string()])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    });
    text.split_whitespace().filter_map(|s| s.parse().ok()).collect()
}

/// TERM `pid` and its descendants, then KILL the agent if it ignores it.
fn stop_tree(child: &mut Child) {
    fn term(pid: u32) {
        children(pid).into_iter().for_each(term);
        if let Ok(p) = i32::try_from(pid) {
            unsafe { libc::kill(p, libc::SIGTERM) };
        }
    }
    term(child.id());
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until && child.try_wait().ok().flatten().is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn file_len(p: &Path) -> u64 {
    std::fs::metadata(p).map_or(0, |m| m.len())
}

/// Watch a running agent until it exits or the detector says silent (then stop its tree).
/// An agent that exited while a poll ran is finished, never silent.
pub fn watch_agent(child: &mut Child, w: &Watch) -> std::io::Result<Watched> {
    let now = || log::now_millis();
    let mut calls = w.events.map(|d| ToolCalls::new(d, w.run, w.agent));
    let mut sample = || Signals {
        log_bytes: file_len(w.log),
        pane_bytes: (w.pane)(),
        tool_calls: calls.as_mut().map_or(0, ToolCalls::count),
    };
    let mut mark = SystemTime::now();
    let mut det = Detector::new(w.bound_ms, now(), sample());
    let poll = Duration::from_millis((w.bound_ms / 20).clamp(20, 1000));
    loop {
        if let Some(st) = child.try_wait()? {
            // A signal death has no code: a crash, like bash.
            return Ok(Watched::Exited(st.code().unwrap_or(1)));
        }
        if (w.interrupt)() {
            stop_tree(child);
            return Ok(Watched::Interrupted);
        }
        let verdict = det.poll(now(), sample(), (w.paused)(), || worktree_active(w.worktree, &mut mark));
        if verdict == Verdict::Silent {
            if let Some(st) = child.try_wait()? {
                return Ok(Watched::Exited(st.code().unwrap_or(1)));
            }
            stop_tree(child);
            return Ok(Watched::Silent);
        }
        std::thread::sleep(poll);
    }
}

/// `silent graph <phase> <iter>/<max> (<bound>s)`: the reason the parent reads. `send` runs
/// once per (run, worker, phase, iteration): a marker file makes a second call a no-op.
pub fn silence_report(repo: &Path, run: &str, wid: &str, phase: Phase, iter: u32, max: u32, bound_ms: u64, send: impl FnOnce(&str)) -> String {
    let reason = format!("silent graph {} {iter}/{max} ({}s)", phase.as_str(), bound_ms as f64 / 1000.0);
    let dir: PathBuf = repo.join(".orch/run");
    let marker = dir.join(format!("{run}.{wid}.silent.{}.{iter}", phase.as_str()));
    if std::fs::create_dir_all(&dir).is_ok() && std::fs::OpenOptions::new().write(true).create_new(true).open(marker).is_ok() {
        send(&reason);
    }
    reason
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::paths::env_lock;
    use crate::run_loop::{self, AgentEnd, ExitClass, VerifyEnd};
    use std::cell::RefCell;

    fn sig(log_bytes: u64, pane_bytes: u64, tool_calls: u64) -> Signals {
        Signals { log_bytes, pane_bytes, tool_calls }
    }

    #[test]
    fn any_one_signal_restarts_the_clock_and_pause_freezes_it() {
        let mut d = Detector::new(1000, 0, sig(0, 0, 0));
        let never = || false;
        assert_eq!(d.poll(999, sig(0, 0, 0), false, never), Verdict::Alive);
        // Each signal alone, at the edge of the bound, keeps it alive.
        for (i, s) in [sig(1, 0, 0), sig(1, 1, 0), sig(1, 1, 1)].into_iter().enumerate() {
            let t = 999 + 1000 * (i as u64 + 1);
            assert_eq!(d.poll(t, s, false, never), Verdict::Alive, "signal {i}");
        }
        // A shrink is a baseline, not activity.
        assert_eq!(d.poll(4999, sig(1, 0, 1), false, never), Verdict::Silent);
        // A heavy-slot wait never spends the bound, however long.
        let mut d = Detector::new(1000, 0, sig(0, 0, 0));
        for t in (500..20_000).step_by(500) {
            assert_eq!(d.poll(t, sig(0, 0, 0), true, never), Verdict::Alive);
        }
        assert_eq!(d.poll(20_499, sig(0, 0, 0), false, never), Verdict::Alive, "clock restarted at the last paused poll (19 500)");
        assert_eq!(d.poll(20_500, sig(0, 0, 0), false, never), Verdict::Silent);
        // An edit at expiry restarts it; the walk is asked only at expiry.
        let mut d = Detector::new(1000, 0, sig(0, 0, 0));
        assert_eq!(d.poll(500, sig(0, 0, 0), false, || panic!("not at expiry")), Verdict::Alive);
        assert_eq!(d.poll(1000, sig(0, 0, 0), false, || true), Verdict::Alive);
        assert_eq!(d.poll(1999, sig(0, 0, 0), false, || panic!("clock restarted")), Verdict::Alive);
    }

    #[test]
    fn one_threshold_table_serves_the_loop_and_stuck() {
        let _g = env_lock();
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        std::env::set_var("CDAMUX_CONFIG", &cfg);
        for k in ["ORCH_SILENT_GRAPH_SECS", "CDAMUX_STUCK_QUIET_MINS"] {
            std::env::remove_var(k);
        }
        assert_eq!(silent_ms(Phase::Implement), Some(900_000));
        assert_eq!(silent_ms(Phase::Fix), Some(900_000));
        assert_eq!(silent_ms(Phase::Interactive), Some(u64::from(stuck::DEFAULT_STUCK_QUIET_MINS) * 60_000));

        std::fs::write(&cfg, "schema_version = 1\n[run.watchdog]\nfix_secs = 60\n").unwrap();
        assert_eq!((silent_ms(Phase::Implement), silent_ms(Phase::Fix)), (Some(900_000), Some(60_000)));
        std::env::set_var("ORCH_SILENT_GRAPH_SECS", "0.8");
        assert_eq!((silent_ms(Phase::Implement), silent_ms(Phase::Fix)), (Some(800), Some(800)), "shim env wins");
        std::env::set_var("ORCH_SILENT_GRAPH_SECS", "abc");
        assert_eq!(silent_ms(Phase::Implement), Some(900_000), "not a number: config");
        // The stuck rule reads the same table row.
        std::env::set_var("CDAMUX_STUCK_QUIET_MINS", "7");
        assert_eq!(silent_ms(Phase::Interactive), Some(420_000));
        assert_eq!(stuck::quiet_secs(), 420);
        std::env::set_var("CDAMUX_STUCK_QUIET_MINS", "0");
        assert_eq!((silent_ms(Phase::Interactive), stuck::quiet_secs()), (None, 0));
        for k in ["CDAMUX_CONFIG", "ORCH_SILENT_GRAPH_SECS", "CDAMUX_STUCK_QUIET_MINS"] {
            std::env::remove_var(k);
        }
    }

    /// Run `script` as a stub agent under the real watcher and the real loop. Returns the
    /// loop outcome, the classes it recorded and the hops taken.
    fn drive(script: &str, bound_ms: u64, events: Option<&Path>) -> (run_loop::Outcome, Vec<(i32, ExitClass)>, u32) {
        let wt = tempfile::tempdir().unwrap();
        let logdir = tempfile::tempdir().unwrap();
        let log = logdir.path().join("w.log");
        let exits = RefCell::new(Vec::new());
        let hops = RefCell::new(0);
        let out = run_loop::run(
            3,
            |i| {
                *hops.borrow_mut() = i;
                let mut child = Command::new("sh").arg("-c").arg(script).current_dir(wt.path()).spawn().unwrap();
                let w = Watch {
                    bound_ms,
                    worktree: wt.path(),
                    log: &log,
                    events,
                    run: Some("run-wd"),
                    agent: None,
                    pane: &|| 0,
                    paused: &|| false,
                    interrupt: &|| false,
                };
                match watch_agent(&mut child, &w).unwrap() {
                    Watched::Exited(rc) => AgentEnd { rc, agent_ok: false, silent: None, refused: None },
                    Watched::Interrupted => unreachable!("this test never interrupts"),
                    Watched::Silent => AgentEnd { rc: RC_SILENT, agent_ok: false, silent: Some("silent graph implement 1/3 (0.4s)".into()), refused: None },
                }
            },
            || VerifyEnd { rc: 0, class: "ok", detail: String::new() },
            |rc, class| exits.borrow_mut().push((rc, class)),
        );
        (out, exits.into_inner(), hops.into_inner())
    }

    #[test]
    fn a_stub_with_no_sign_of_life_is_stopped_silent_and_the_next_hop_is_skipped() {
        let (out, exits, hops) = drive("sleep 30", 400, None);
        assert_eq!(out.rc, 6);
        assert!(out.reason.starts_with("silent graph implement"), "{}", out.reason);
        assert_eq!(exits, [(6, ExitClass::Silent)]);
        assert_eq!(hops, 1, "blocked once: no fix hop, no verify");
    }

    #[test]
    fn an_agent_that_only_exits_6_is_infra_not_silent() {
        let (out, exits, _) = drive("exit 6", 400, None);
        assert_eq!(out.rc, 4);
        assert_eq!(exits, [(6, ExitClass::Infra)]);
    }

    #[test]
    fn edits_alone_keep_a_print_mode_stub_alive() {
        // Prints nothing and calls no tool; only writes files for ~1.2 s (3x the bound).
        let (out, _, _) = drive("for i in 1 2 3 4 5 6 7 8; do sleep 0.15; echo $i > f; done", 400, None);
        assert_eq!(out.rc, 0, "{}", out.reason);
    }

    #[test]
    fn tool_call_events_alone_keep_a_stub_alive() {
        let _g = env_lock();
        let events = tempfile::tempdir().unwrap();
        let dir = events.path().to_path_buf();
        let feeder = {
            let dir = dir.clone();
            std::thread::spawn(move || {
                for _ in 0..8 {
                    std::thread::sleep(Duration::from_millis(150));
                    let mut ev = log::NewEvent::new("tool.call", serde_json::json!({"tool": "Bash"}));
                    ev.run = Some("run-wd".into());
                    log::append_at(&dir, ev, log::now_millis(), 1 << 20).unwrap();
                    // Another run's calls are not this run's activity.
                    let mut other = log::NewEvent::new("tool.call", serde_json::json!({}));
                    other.run = Some("run-other".into());
                    log::append_at(&dir, other, log::now_millis(), 1 << 20).unwrap();
                }
            })
        };
        let (out, _, _) = drive("sleep 1.3", 400, Some(&dir));
        feeder.join().unwrap();
        assert_eq!(out.rc, 0, "{}", out.reason);

        // The other run's calls alone do not count.
        let events = tempfile::tempdir().unwrap();
        let dir = events.path().to_path_buf();
        let feeder = {
            let dir = dir.clone();
            std::thread::spawn(move || {
                for _ in 0..6 {
                    std::thread::sleep(Duration::from_millis(100));
                    let mut other = log::NewEvent::new("tool.call", serde_json::json!({}));
                    other.run = Some("run-other".into());
                    log::append_at(&dir, other, log::now_millis(), 1 << 20).unwrap();
                }
            })
        };
        let (out, _, _) = drive("sleep 30", 400, Some(&dir));
        feeder.join().unwrap();
        assert_eq!(out.rc, 6);
    }

    #[test]
    fn log_bytes_alone_keep_a_stub_alive() {
        let wt = tempfile::tempdir().unwrap();
        let logdir = tempfile::tempdir().unwrap();
        let log = logdir.path().join("w.log");
        let script = format!("for i in 1 2 3 4 5 6 7 8; do sleep 0.15; echo x >> {}; done", log.display());
        let mut child = Command::new("sh").arg("-c").arg(script).spawn().unwrap();
        let w = Watch { bound_ms: 400, worktree: wt.path(), log: &log, events: None, run: None, agent: None, pane: &|| 0, paused: &|| false, interrupt: &|| false };
        assert_eq!(watch_agent(&mut child, &w).unwrap(), Watched::Exited(0));
    }

    #[test]
    fn pane_bytes_alone_keep_a_stub_alive_and_a_heavy_wait_pauses_the_clock() {
        let wt = tempfile::tempdir().unwrap();
        let logdir = tempfile::tempdir().unwrap();
        let log = logdir.path().join("w.log");
        let t0 = Instant::now();
        let mut child = Command::new("sleep").arg("1.2").spawn().unwrap();
        let grow = || t0.elapsed().as_millis() as u64 / 100;
        let w = Watch { bound_ms: 400, worktree: wt.path(), log: &log, events: None, run: None, agent: None, pane: &grow, paused: &|| false, interrupt: &|| false };
        assert_eq!(watch_agent(&mut child, &w).unwrap(), Watched::Exited(0));

        let t0 = Instant::now();
        let mut child = Command::new("sleep").arg("1.2").spawn().unwrap();
        let waiting = || t0.elapsed() < Duration::from_millis(1000);
        let w = Watch { bound_ms: 400, worktree: wt.path(), log: &log, events: None, run: None, agent: None, pane: &|| 0, paused: &waiting, interrupt: &|| false };
        assert_eq!(watch_agent(&mut child, &w).unwrap(), Watched::Exited(0), "queued on the heavy lock: not silence");
    }

    #[test]
    fn silence_reports_once_per_iteration() {
        let repo = tempfile::tempdir().unwrap();
        let sent = RefCell::new(Vec::new());
        let go = |iter| silence_report(repo.path(), "r1", "463", Phase::Fix, iter, 3, 250, |m| sent.borrow_mut().push(m.to_string()));
        assert_eq!(go(2), "silent graph fix 2/3 (0.25s)");
        go(2);
        go(3);
        assert_eq!(sent.into_inner(), ["silent graph fix 2/3 (0.25s)", "silent graph fix 3/3 (0.25s)"]);
    }
}

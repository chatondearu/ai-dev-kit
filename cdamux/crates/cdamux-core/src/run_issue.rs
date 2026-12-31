//! `cdamux run --repo R --issue N` (PLAN-679 slice 5b, ADR-031, ADR-028, ADR-020 decision 5):
//! one issue from a worktree to a pull request. Prepare (worktree, context, prompt), the
//! implement/fix + verify loop of [`crate::run_loop`], one bounded "open the PR" agent step when
//! the green loop left none, `run.*` and `task.*` events, the heartbeat and the end notice to
//! the parent. With a [`Host::ship`] pipeline the run goes on from the PR through verifier,
//! review, CI watch and a meta merge ([`crate::run_ship`], #757); [`Host`] itself has no merge
//! method. The agent, verify and `gh` sit behind [`Host`], so the state machine is tested with
//! a stub host.

use crate::log::{emit, NewEvent};
use crate::run_loop::{self, agent_class, AgentEnd, ExitClass, Outcome, VerifyEnd, RC_DONE, RC_STOPPED};
use crate::run_ship::{self, Ship};
use crate::run_steer::{self, RC_STEERED_TWICE, STEERED_TWICE_REASON};
use crate::task::{self, NewTask};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Reason of a run that ended because the PR was merged by someone else (#374).
pub const MERGED_REASON: &str = "merged by maintainer";
/// `ORCH_HEARTBEAT_SECS` default (ADR-020 decision 5).
pub const DEFAULT_HEARTBEAT_SECS: f64 = 300.0;
/// Agent hop of the open-PR step (not an iteration of the loop).
pub const PHASE_OPEN_PR: &str = "open-pr";
/// Parent lines stay far below the 2 KiB message cap.
const REASON_MAX: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    /// `OPEN` or `MERGED`.
    pub state: String,
}

/// What [`Host::prepare`] made ready.
pub struct Prepared {
    pub wt: PathBuf,
    pub prompt: PathBuf,
    pub title: String,
}

/// One agent hop: `phase` is `implement`, `fix` or [`PHASE_OPEN_PR`].
pub struct Step<'a> {
    pub wt: &'a Path,
    pub prompt: &'a Path,
    pub iter: u32,
    pub max: u32,
    pub phase: &'static str,
    /// A quality retry: the agent runs with one more step of effort (ADR-024 §2).
    pub retry: bool,
    /// Polled while the agent runs: `true` means a steer arrived, stop the agent now.
    pub interrupt: &'a dyn Fn() -> bool,
}

/// Everything a run touches outside its own logic. There is no merge method on purpose.
pub trait Host {
    /// Worktree on the issue branch, run context, rendered worker prompt.
    fn prepare(&self) -> Result<Prepared, String>;
    /// The OPEN PR of `branch`, else a MERGED one this run produced (not a stale one from an
    /// earlier run); `Err` when the lookup failed (read as none).
    fn pr(&self, branch: &str) -> Result<Option<Pr>, String>;
    fn agent(&self, step: &Step) -> AgentEnd;
    /// A writer hop is about to run at this task tier (graph plan): the verifier of the run
    /// must not be below it.
    fn wrote_at(&self, _tier: &str) {}
    /// Every agent end with its class (`agent.exit` event).
    fn agent_exit(&self, wt: &Path, rc: i32, class: ExitClass);
    /// Slice verify of the worktree.
    fn verify(&self, wt: &Path) -> VerifyEnd;
    /// The ship pipeline of an opened PR (verifier, review, CI, meta merge); `None` ends the
    /// run at the PR, as before #757.
    fn ship(&self) -> Option<&dyn Ship> {
        None
    }
}

/// `(kind, text)` to the parent; a no-op without a parent.
pub type Notify = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub struct Cfg {
    pub repo: PathBuf,
    pub issue: String,
    pub branch: String,
    pub default_branch: String,
    pub run: String,
    pub max_iter: u32,
    /// Heartbeat period; `None` without a parent.
    pub heartbeat: Option<Duration>,
    pub notify: Notify,
}

/// How a run ended: the loop rc (0 done, 4 stopped, 5 blocked, 6 silent, 7 steered, 1 other)
/// and the `done:` / `blocked:` line the bash prints.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub rc: i32,
    pub message: String,
    pub pr: Option<u64>,
    pub task: Option<String>,
}

/// `ORCH_HEARTBEAT_SECS`: a positive number (a fraction in tests); anything else is 300.
pub fn heartbeat_period(raw: Option<&str>) -> Duration {
    let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.') && s.matches('.').count() <= 1;
    let secs = raw.map(str::trim).filter(|s| ok(s)).and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0);
    Duration::from_secs_f64(secs.unwrap_or(DEFAULT_HEARTBEAT_SECS))
}

/// The one publishing form of the run prompts: the text guard's own (ADR-019). The
/// `cdamux worker` helpers need a worker record that a run agent does not have.
pub fn publish_command(branch: &str) -> String {
    format!("git push origin HEAD:refs/heads/{branch}")
}

/// Prompt of the open-PR step, in commands the run agent's guard accepts.
pub fn open_pr_prompt(issue: &str, branch: &str, base: &str) -> String {
    let numeric = !issue.is_empty() && issue.chars().all(|c| c.is_ascii_digit());
    let body = if numeric {
        format!("open a pull request with `Closes #{issue}` in the body.")
    } else {
        "open a pull request. Do not create a GitHub issue; mention the foam/board card in the body.".to_string()
    };
    let publish = publish_command(branch);
    format!(
        "Commit all changes in this worktree, push branch `{branch}`, and {body}\n\
Do not merge. Stay on `{branch}`.\n\
Commit with `git commit -F <file>`.\n\
Push with exactly: `{publish}`\n\
Write the PR body to `.orch/pr-body.md` with the Write tool, then open the PR with exactly:\n\
`gh pr create --title \"<title>\" --body-file .orch/pr-body.md --base {base}`\n\
Never force, an inline body, `$(…)`, a heredoc or `-R`.\n"
    )
}

/// One `report` to the parent every `every`, naming the phase (ADR-020 decision 5). The first
/// tick waits one full period; `stop` ends it before the run-end line.
struct Heartbeat {
    stop: Arc<(Mutex<bool>, Condvar)>,
    handle: std::thread::JoinHandle<()>,
}

impl Heartbeat {
    fn start(every: Duration, phase: Arc<Mutex<String>>, issue: String, notify: Notify) -> Self {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let flag = Arc::clone(&stop);
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            let (lock, cv) = &*flag;
            loop {
                let Ok(guard) = lock.lock() else { return };
                let Ok((guard, _)) = cv.wait_timeout_while(guard, every, |stopped| !*stopped) else { return };
                if *guard {
                    return;
                }
                drop(guard);
                let phase = phase.lock().map(|p| p.clone()).unwrap_or_default();
                notify("report", &format!("heartbeat phase={phase} age={}s issues={issue}", started.elapsed().as_secs()));
            }
        });
        Self { stop, handle }
    }

    fn stop(self) {
        if let Ok(mut s) = self.stop.0.lock() {
            *s = true;
        }
        self.stop.1.notify_all();
        let _ = self.handle.join();
    }
}

fn cut(s: &str) -> String {
    s.chars().take(REASON_MAX).collect()
}

fn blocked(rc: i32, reason: &str) -> Report {
    Report { rc, message: format!("blocked: {reason}"), pr: None, task: None }
}

/// Run one issue. Every event append is fail-open: a missing log never stops the work.
pub fn execute(host: &dyn Host, cfg: &Cfg) -> Report {
    let event = |kind: &str, data: Value| {
        let mut ev = NewEvent::new(kind, data).client("cdamux-run");
        ev.run = Some(cfg.run.clone());
        ev.repo = Some(cfg.repo.display().to_string());
        emit(ev);
    };
    event("run.start", json!({"mode": "run", "issues": [cfg.issue]}));
    let mut extra = Map::new();
    extra.insert("kind".into(), json!("issue"));
    extra.insert("branch".into(), json!(cfg.branch));
    let task_id = task::create(NewTask {
        title: format!("issue {}", cfg.issue),
        github_issue: cfg.issue.parse().ok(),
        run: Some(cfg.run.clone()),
        repo: Some(cfg.repo.display().to_string()),
        extra,
        ..Default::default()
    })
    .ok();
    let update = |fields: &[(&str, Value)]| {
        if let Some(id) = &task_id {
            let _ = task::update(id, fields.iter().map(|(k, v)| (k.to_string(), v.clone())).collect());
        }
    };
    let phase = Arc::new(Mutex::new("prepare".to_string()));
    let set_phase = |p: &str| {
        if let Ok(mut g) = phase.lock() {
            *g = p.to_string();
        }
    };
    let heartbeat = cfg.heartbeat.map(|d| Heartbeat::start(d, Arc::clone(&phase), cfg.issue.clone(), Arc::clone(&cfg.notify)));

    let mut report = body(host, cfg, task_id.as_deref(), &update, &set_phase);
    report.task = task_id.clone();

    // The heartbeat stops before the run-end line, so a short run sends none on its way out.
    if let Some(h) = heartbeat {
        h.stop();
    }
    let ok = report.rc == 0;
    let mut end = vec![("status", json!(if ok { "done" } else { "blocked" })), ("message", json!(cut(&report.message)))];
    if let Some(n) = report.pr {
        end.push(("pr", json!(n)));
    }
    update(&end);
    event("run.end", json!({"status": if ok { "ok" } else { "blocked" }, "issues": [cfg.issue]}));
    let line = if ok { format!("issue {} {}", cfg.issue, report.message) } else { format!("issue {} {}", cfg.issue, cut(&report.message)) };
    (cfg.notify)(if ok { "done" } else { "error" }, &line);
    report
}

fn body(host: &dyn Host, cfg: &Cfg, task: Option<&str>, update: &dyn Fn(&[(&str, Value)]), set_phase: &dyn Fn(&str)) -> Report {
    let prep = match host.prepare() {
        Ok(p) => p,
        Err(e) => return blocked(1, &format!("cannot prepare issue {}: {e}", cfg.issue)),
    };
    update(&[("status", json!("running")), ("title", json!(format!("issue {}: {}", cfg.issue, prep.title))), ("message", json!("implement"))]);

    let max = cfg.max_iter;
    let merged = || matches!(host.pr(&cfg.branch), Ok(Some(pr)) if pr.state == "MERGED");
    // Steers (ADR-031 §4): consumed while an implement/fix agent runs. The first relaunches the
    // agent with a correction, the second stops the run. One that lands outside a hop is dropped.
    let target = crate::log::log_dir().ok().zip(task).map(|(dir, t)| run_steer::Target {
        dir,
        task: t.to_string(),
        run: cfg.run.clone(),
        run_dir: cfg.repo.join(".orch/run"),
        // The worker id of a direct run is the issue id.
        wid: cfg.issue.clone(),
    });
    let steering = run_steer::Steering::default();
    let prompt = RefCell::new(prep.prompt.clone());
    let mut out = run_loop::run_with(
        max,
        |_| merged().then(|| Outcome { rc: RC_DONE, reason: MERGED_REASON.into() }),
        |i| {
            let phase = if i == 1 { "implement" } else { "fix" };
            set_phase(phase);
            update(&[("message", json!(format!("{phase} {i}/{max}")))]);
            steering.hop(
                target.as_ref(),
                &prep.wt,
                &prompt,
                &|cur, poll| host.agent(&Step { wt: &prep.wt, prompt: cur, iter: i, max, phase, retry: i > 1, interrupt: poll }),
                &|rc| host.agent_exit(&prep.wt, rc, ExitClass::Steered),
                &|| update(&[("message", json!(format!("{phase} {i}/{max} (steered)")))]),
            )
        },
        || {
            set_phase("verify");
            host.verify(&prep.wt)
        },
        // A second steer already wrote its `agent.exit` (steered) above.
        |rc, class| {
            if !steering.stopped() {
                host.agent_exit(&prep.wt, rc, class);
            }
        },
    );
    if steering.stopped() {
        out = Outcome { rc: RC_STEERED_TWICE, reason: STEERED_TWICE_REASON.into() };
    }
    if out.rc != RC_DONE {
        return blocked(out.rc, &out.reason);
    }
    let done = |pr: Pr| {
        if pr.state == "MERGED" {
            return Report { rc: 0, message: format!("done: {MERGED_REASON}"), pr: Some(pr.number), task: None };
        }
        let Some(ship) = host.ship() else {
            return Report { rc: 0, message: format!("done: PR #{} open", pr.number), pr: Some(pr.number), task: None };
        };
        set_phase("ship");
        update(&[("message", json!(format!("ship PR #{}", pr.number)))]);
        let cx = run_ship::Ctx {
            run: Some(&cfg.run),
            parent: task,
            issue: cfg.issue.parse().unwrap_or(0),
            title: &prep.title,
            pr: pr.number,
            wt: &prep.wt,
            verifier: run_ship::verifier_on(),
        };
        ship.bind_steer(target.clone());
        let s = run_ship::ship(ship, &cx);
        // A second steer of a ship-fix hop stops the run, as in the implement/fix loop.
        if ship.steered_twice() {
            return Report { rc: RC_STEERED_TWICE, message: format!("blocked: {STEERED_TWICE_REASON}"), pr: Some(pr.number), task: None };
        }
        Report { rc: s.rc, message: s.message, pr: Some(pr.number), task: None }
    };
    if out.reason == MERGED_REASON {
        return Report { rc: 0, message: format!("done: {MERGED_REASON}"), pr: None, task: None };
    }

    set_phase("pr");
    let lookup = || host.pr(&cfg.branch).ok().flatten();
    if let Some(pr) = lookup() {
        return done(pr);
    }
    // Green loop, no PR: one bounded "commit, push, open PR" agent step (#374).
    let prompt = prep.wt.join(".orch/open-pr-prompt.md");
    let written = crate::orch_dir::create(&prep.wt.join(".orch"))
        .and_then(|()| std::fs::write(&prompt, open_pr_prompt(&cfg.issue, &cfg.branch, &cfg.default_branch)));
    if let Err(e) = written {
        return blocked(1, &format!("cannot write the open-PR prompt: {e}"));
    }
    set_phase(PHASE_OPEN_PR);
    update(&[("message", json!("open missing PR"))]);
    let end = host.agent(&Step { wt: &prep.wt, prompt: &prompt, iter: 1, max: 1, phase: PHASE_OPEN_PR, retry: false, interrupt: &|| false });
    host.agent_exit(&prep.wt, end.rc, agent_class(end.rc, end.agent_ok));
    if let Some(why) = &end.refused {
        return blocked(RC_STOPPED, &run_loop::refused_reason(why));
    }
    match lookup() {
        Some(pr) => done(pr),
        None => blocked(1, &format!("no PR for branch {}", cfg.branch)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempHome;
    use crate::run_loop::{RC_EXHAUSTED, RC_HOSTLAB};
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// Scripted host: agent rcs, verify results and PR lookups come off queues; every call is
    /// recorded as `phase#iter`.
    struct Fake {
        _dir: tempfile::TempDir,
        wt: PathBuf,
        agents: RefCell<VecDeque<i32>>,
        verifies: RefCell<VecDeque<(i32, &'static str)>>,
        /// One answer per `pr` call; the last one repeats.
        prs: RefCell<VecDeque<Option<Pr>>>,
        /// The open-PR step makes the PR appear (as the real agent would).
        pr_after_open: Option<Pr>,
        calls: RefCell<Vec<String>>,
        /// Every agent hop is refused at launch with this.
        refusal: Option<String>,
        /// One steer is written during each implement/fix hop while this holds any.
        steers: RefCell<VecDeque<String>>,
        /// `rc:class` of every `agent_exit`.
        exits: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(agents: &[i32], verifies: &[(i32, &'static str)], prs: Vec<Option<Pr>>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            Self {
                wt: dir.path().to_path_buf(),
                _dir: dir,
                agents: RefCell::new(agents.iter().copied().collect()),
                verifies: RefCell::new(verifies.iter().copied().collect()),
                prs: RefCell::new(prs.into()),
                pr_after_open: None,
                calls: RefCell::default(),
                refusal: None,
                steers: RefCell::default(),
                exits: RefCell::default(),
            }
        }
    }

    fn open(n: u64) -> Option<Pr> {
        Some(Pr { number: n, state: "OPEN".into() })
    }

    fn merged(n: u64) -> Option<Pr> {
        Some(Pr { number: n, state: "MERGED".into() })
    }

    impl Host for Fake {
        fn prepare(&self) -> Result<Prepared, String> {
            Ok(Prepared { wt: self.wt.clone(), prompt: self.wt.join("prompt.md"), title: "t".into() })
        }
        fn pr(&self, _: &str) -> Result<Option<Pr>, String> {
            let mut q = self.prs.borrow_mut();
            Ok(if q.len() > 1 { q.pop_front().unwrap() } else { q.front().cloned().flatten() })
        }
        fn agent(&self, s: &Step) -> AgentEnd {
            self.calls.borrow_mut().push(format!("{}#{}{}", s.phase, s.iter, if s.retry { "+effort" } else { "" }));
            if s.phase == PHASE_OPEN_PR {
                if let Some(pr) = self.pr_after_open.clone() {
                    *self.prs.borrow_mut() = VecDeque::from([Some(pr)]);
                }
                return AgentEnd { rc: 0, agent_ok: false, silent: None, refused: None };
            }
            if let Some(text) = self.steers.borrow_mut().pop_front() {
                let id = task::Tasks::load().tasks.keys().next().cloned().unwrap();
                task::steer(&id, &text).unwrap();
                assert!((s.interrupt)(), "the steer is seen while the agent runs");
                return AgentEnd { rc: 1, agent_ok: false, silent: None, refused: None };
            }
            let rc = self.agents.borrow_mut().pop_front().unwrap_or(0);
            AgentEnd { rc, agent_ok: false, silent: None, refused: self.refusal.clone() }
        }
        fn agent_exit(&self, _: &Path, rc: i32, class: ExitClass) {
            self.exits.borrow_mut().push(format!("{rc}:{}", class.as_str()));
        }
        fn verify(&self, _: &Path) -> VerifyEnd {
            self.calls.borrow_mut().push("verify".into());
            let (rc, class) = self.verifies.borrow_mut().pop_front().unwrap_or((0, "ok"));
            VerifyEnd { rc, class, detail: "lab-up".into() }
        }
    }

    fn cfg(max_iter: u32, notify: Notify) -> Cfg {
        Cfg {
            repo: PathBuf::from("/repo"),
            issue: "42".into(),
            branch: "feat/42-issue-42".into(),
            default_branch: "main".into(),
            run: "r-test".into(),
            max_iter,
            heartbeat: None,
            notify,
        }
    }

    fn quiet() -> (Notify, Arc<Mutex<Vec<(String, String)>>>) {
        let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let sink = Arc::clone(&seen);
        (Arc::new(move |k: &str, t: &str| sink.lock().unwrap().push((k.into(), t.into()))), seen)
    }

    #[test]
    fn green_loop_with_a_pr_is_done_and_notifies_once() {
        let _home = TempHome::new();
        let host = Fake::new(&[0], &[(0, "ok")], vec![None, open(7)]);
        let (notify, seen) = quiet();
        let r = execute(&host, &cfg(10, notify));
        assert_eq!((r.rc, r.pr, r.message.as_str()), (0, Some(7), "done: PR #7 open"));
        assert_eq!(*host.calls.borrow(), ["implement#1", "verify"]);
        assert_eq!(*seen.lock().unwrap(), [("done".to_string(), "issue 42 done: PR #7 open".to_string())]);
    }

    #[test]
    fn fix_hop_after_a_product_failure_then_done() {
        let _home = TempHome::new();
        let host = Fake::new(&[0, 0], &[(1, "product"), (0, "ok")], vec![open(8)]);
        let r = execute(&host, &cfg(10, quiet().0));
        assert_eq!(r.rc, 0);
        assert_eq!(*host.calls.borrow(), ["implement#1", "verify", "fix#2+effort", "verify"]);
    }

    #[test]
    fn iteration_cap_stops_without_another_hop() {
        let _home = TempHome::new();
        let host = Fake::new(&[0, 0, 0], &[(1, "product"), (1, "product")], vec![None]);
        let (notify, seen) = quiet();
        let r = execute(&host, &cfg(1, notify));
        assert_eq!(r.rc, RC_EXHAUSTED);
        assert_eq!(*host.calls.borrow(), ["implement#1", "verify"]);
        assert_eq!(seen.lock().unwrap()[0].0, "error", "a blocked run is a kind=error notice");
    }

    #[test]
    fn crash_and_hostlab_keep_the_loop_rcs() {
        let _home = TempHome::new();
        let crash = Fake::new(&[1], &[], vec![None]);
        let r = execute(&crash, &cfg(10, quiet().0));
        assert_eq!((r.rc, r.message.as_str()), (RC_STOPPED, "blocked: infra: agent exited 1"));
        assert!(!crash.calls.borrow().contains(&"verify".to_string()), "a crash is not verified");
        let lab = Fake::new(&[0], &[(1, "hostlab")], vec![None]);
        assert_eq!(execute(&lab, &cfg(10, quiet().0)).rc, RC_HOSTLAB);
    }

    #[test]
    fn a_refused_launch_reaches_the_report_the_task_and_the_parent() {
        let _home = TempHome::new();
        let mut host = Fake::new(&[127], &[], vec![None]);
        host.refusal = Some("trust: not allowed".into());
        let (notify, seen) = quiet();
        let r = execute(&host, &cfg(10, notify));
        let why = "blocked: infra: agent did not start: trust: not allowed";
        assert_eq!((r.rc, r.message.as_str()), (RC_STOPPED, why));
        assert_eq!(*seen.lock().unwrap(), [("error".to_string(), format!("issue 42 {why}"))]);
        let events = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
        assert!(events.iter().any(|e| e["type"] == "task.update" && e.to_string().contains(why)), "{events:?}");
    }

    #[test]
    fn merged_mid_run_stops_before_another_hop_and_is_done() {
        let _home = TempHome::new();
        // The PR is merged by the time the second hop would start.
        let host = Fake::new(&[0], &[(1, "product")], vec![None, merged(9)]);
        let (notify, seen) = quiet();
        let r = execute(&host, &cfg(10, notify));
        assert_eq!((r.rc, r.message.as_str()), (0, "done: merged by maintainer"));
        assert_eq!(*host.calls.borrow(), ["implement#1", "verify"]);
        assert_eq!(seen.lock().unwrap()[0].0, "done");
    }

    #[test]
    fn first_steer_relaunches_with_a_correction_and_is_consumed_once() {
        let _home = TempHome::new();
        let host = Fake::new(&[0], &[(0, "ok")], vec![open(7)]);
        host.steers.borrow_mut().push_back("use the other API".into());
        let r = execute(&host, &cfg(10, quiet().0));
        assert_eq!((r.rc, r.pr), (0, Some(7)));
        assert_eq!(*host.calls.borrow(), ["implement#1", "implement#1", "verify"], "a steer is not an iteration");
        assert_eq!(host.exits.borrow()[0], "1:steered");
        let prompt = std::fs::read_to_string(host.wt.join(".orch/steer-prompt.md")).unwrap();
        assert!(prompt.contains("## Correction\nuse the other API"), "{prompt}");
        let events = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
        assert_eq!(events.iter().filter(|e| e["type"] == "task.steer.ack").count(), 1, "consumed once");
    }

    #[test]
    fn a_second_steer_stops_the_run_with_rc_4() {
        let _home = TempHome::new();
        let twice = Fake::new(&[0], &[(0, "ok")], vec![None]);
        twice.steers.borrow_mut().extend(["one".to_string(), "two".to_string()]);
        let r = execute(&twice, &cfg(10, quiet().0));
        assert_eq!((r.rc, r.message.as_str()), (4, "blocked: steered twice; parent decides"));
        assert_eq!(*twice.calls.borrow(), ["implement#1", "implement#1"], "no verify, no next hop");
        assert_eq!(*twice.exits.borrow(), ["1:steered", "1:steered"], "one agent.exit per hop");
    }

    #[test]
    fn no_pr_runs_one_open_pr_step_then_looks_again() {
        let _home = TempHome::new();
        let mut host = Fake::new(&[0], &[(0, "ok")], vec![None]);
        host.pr_after_open = open(11);
        let r = execute(&host, &cfg(10, quiet().0));
        assert_eq!((r.rc, r.pr), (0, Some(11)));
        assert_eq!(*host.calls.borrow(), ["implement#1", "verify", "open-pr#1"]);
        let prompt = std::fs::read_to_string(host.wt.join(".orch/open-pr-prompt.md")).unwrap();
        assert!(prompt.contains("Closes #42") && prompt.contains("`git push origin HEAD:refs/heads/feat/42-issue-42`"));
        assert!(prompt.contains("`gh pr create --title") && !prompt.contains("cdamux worker"), "{prompt}");
        // Still no PR after the step: blocked, rc 1.
        let none = Fake::new(&[0], &[(0, "ok")], vec![None]);
        let r = execute(&none, &cfg(10, quiet().0));
        assert_eq!((r.rc, r.message.as_str()), (1, "blocked: no PR for branch feat/42-issue-42"));
    }

    #[test]
    fn events_rebuild_the_same_tasks_and_run_after_the_caches_are_gone() {
        let home = TempHome::new();
        let host = Fake::new(&[0], &[(0, "ok")], vec![None, open(7)]);
        let r = execute(&host, &cfg(10, quiet().0));
        let task = r.task.clone().unwrap();
        let events = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
        let kinds: Vec<&str> = events.iter().filter_map(|e| e["type"].as_str()).collect();
        assert_eq!(kinds.first(), Some(&"run.start"));
        assert_eq!(kinds.last(), Some(&"run.end"));
        assert!(kinds.contains(&"task.create") && kinds.contains(&"task.update"));
        let live = task::Tasks::fold(&events);
        let t = &live.tasks[&task];
        assert_eq!((t.status.as_str(), t.pr, t.github_issue), ("done", Some(7), Some(42)));
        // Delete every cache: the projection comes back from the log alone.
        for cache in ["proj", "runs"] {
            let _ = std::fs::remove_dir_all(home.path().join(cache));
        }
        assert_eq!(task::Tasks::load().tasks[&task], *t);
    }

    #[test]
    fn heartbeat_period_is_a_positive_number_else_300() {
        assert_eq!(heartbeat_period(None), Duration::from_secs(300));
        assert_eq!(heartbeat_period(Some("0.05")), Duration::from_millis(50));
        for bad in ["", "0", "-1", "1.2.3", "abc", ".", "1e3"] {
            assert_eq!(heartbeat_period(Some(bad)), Duration::from_secs(300), "{bad}");
        }
    }

    #[test]
    fn heartbeat_reports_the_phase_and_stops_before_the_end_line() {
        let _home = TempHome::new();
        struct Slow(Fake);
        impl Host for Slow {
            fn prepare(&self) -> Result<Prepared, String> {
                self.0.prepare()
            }
            fn pr(&self, b: &str) -> Result<Option<Pr>, String> {
                self.0.pr(b)
            }
            fn agent(&self, s: &Step) -> AgentEnd {
                std::thread::sleep(Duration::from_millis(400));
                self.0.agent(s)
            }
            fn agent_exit(&self, w: &Path, rc: i32, c: ExitClass) {
                self.0.agent_exit(w, rc, c)
            }
            fn verify(&self, w: &Path) -> VerifyEnd {
                self.0.verify(w)
            }
        }
        let host = Slow(Fake::new(&[0], &[(0, "ok")], vec![None, open(7)]));
        let (notify, seen) = quiet();
        let mut c = cfg(10, notify);
        c.heartbeat = Some(Duration::from_millis(60));
        execute(&host, &c);
        let lines = seen.lock().unwrap().clone();
        let beats: Vec<&(String, String)> = lines.iter().filter(|(k, _)| k == "report").collect();
        assert!(!beats.is_empty(), "{lines:?}");
        assert!(beats[0].1.starts_with("heartbeat phase=implement age=") && beats[0].1.ends_with("issues=42"), "{}", beats[0].1);
        assert_eq!(lines.last().unwrap().0, "done", "no heartbeat after the end line");
    }
}

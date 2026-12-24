//! Failure class of the run loop (PLAN-679 slice 6, ADR-024 §2, ADR-020, ADR-031 §4): the
//! loop port of `orch_graph_worker` and `orch_loop_failure_kind` of the former bash harness. The
//! agent and verify steps are closures, so the loop is tested with stubs and the caller
//! wires the real launch and `verify::run`. The loop never raises the tier (ADR-024); a hop
//! past the first is the quality retry, which callers launch with one more effort step.

use crate::log::{emit, NewEvent};
use serde_json::json;
use std::path::Path;
use std::cell::Cell;

/// Loop rc: verify green.
pub const RC_DONE: i32 = 0;
/// Loop rc: no iteration left (`ORCH_MAX_ITER` exhausted).
pub const RC_EXHAUSTED: i32 = 1;
/// Loop rc: stopped on `infra` or on a second `product` miss; the parent decides.
pub const RC_STOPPED: i32 = 4;
/// Loop rc: blocked by the host lab, no fix hop (ADR-020).
pub const RC_HOSTLAB: i32 = 5;

/// Loop rc: the watchdog stopped a silent agent (ADR-020); blocked, no fix hop.
pub const RC_SILENT: i32 = crate::watchdog::RC_SILENT;

/// `agent.exit.class`. `Steered` and `Killed` are written by the steer slice and the
/// kill path; `Silent` by the watchdog ([`crate::watchdog`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitClass {
    Ok,
    Infra,
    Quality,
    Steered,
    Silent,
    Killed,
}

impl ExitClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Infra => "infra",
            Self::Quality => "quality",
            Self::Steered => "steered",
            Self::Silent => "silent",
            Self::Killed => "killed",
        }
    }
}

/// A non-zero exit is a crash (`infra`) unless the agent vouched for its work with
/// `.orch/agent-ok`; a crash must not be verified on an untouched tree (M11).
pub fn agent_class(rc: i32, agent_ok: bool) -> ExitClass {
    if rc != 0 && !agent_ok {
        ExitClass::Infra
    } else {
        ExitClass::Ok
    }
}

/// One agent hop, as the caller measured it.
pub struct AgentEnd {
    pub rc: i32,
    /// `.orch/agent-ok` exists in the worktree.
    pub agent_ok: bool,
    /// The watchdog stopped the agent (not an agent that exited 6): the block reason.
    pub silent: Option<String>,
    /// The launch was refused, so no agent ran: why.
    pub refused: Option<String>,
}

/// The block reason of a refused launch; unlike `agent exited N`, no agent ran.
pub fn refused_reason(why: &str) -> String {
    format!("infra: agent did not start: {why}")
}

/// Exit code of a drain child (`--under-run`) whose launch was refused: its job stays queued.
pub const RC_REFUSED: u8 = 78;

thread_local! {
    // Per thread: the run's own loop notes and reads them; test threads stay apart.
    static REFUSED: Cell<bool> = const { Cell::new(false) };
    static RAN: Cell<bool> = const { Cell::new(false) };
}

pub fn note_refused() {
    REFUSED.set(true);
}

/// An agent of this run started: a later refusal (a steer relaunch) no longer counts.
pub fn note_ran() {
    RAN.set(true);
}

/// This run was refused before any agent of it started.
pub fn launch_refused() -> bool {
    REFUSED.get() && !RAN.get()
}

/// One verify run: [`crate::verify::Ran`] plus the detailed host-lab class (`lab-up`,
/// `compose`, ...) that names the block reason.
pub struct VerifyEnd {
    pub rc: i32,
    /// `ok`, `product` or `hostlab` (`verify::event_class`).
    pub class: &'static str,
    pub detail: String,
}

/// How the loop ended: its rc and the reason the parent reads (empty on success).
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub rc: i32,
    pub reason: String,
}

fn stop(rc: i32, reason: String) -> Outcome {
    Outcome { rc, reason }
}

/// `agent.exit` (ADR-031 §4), fail-open.
pub fn emit_agent_exit(repo: &Path, rc: i32, class: ExitClass) {
    let mut ev = NewEvent::new("agent.exit", json!({"rc": rc, "class": class.as_str()})).client("cdamux-run");
    ev.run = std::env::var("ORCH_RUN_ID").ok().filter(|r| !r.is_empty());
    ev.repo = Some(repo.display().to_string());
    emit(ev);
}

/// The implement/fix + verify loop. `agent(iter)` runs one hop, `verify()` the slice verify;
/// `on_exit` receives every agent end with its class. A crash stops at once (`infra`); a
/// `product` verify failure gets one retry at the same tier and then stops; a host-lab
/// failure is blocked.
pub fn run(
    max_iter: u32,
    agent: impl FnMut(u32) -> AgentEnd,
    verify: impl FnMut() -> VerifyEnd,
    on_exit: impl FnMut(i32, ExitClass),
) -> Outcome {
    run_with(max_iter, |_| None, agent, verify, on_exit)
}

/// [`run`] with `before(iter)` asked ahead of every hop: `Some(outcome)` ends the loop there
/// (the maintainer merged mid-run, #374).
pub fn run_with(
    max_iter: u32,
    mut before: impl FnMut(u32) -> Option<Outcome>,
    mut agent: impl FnMut(u32) -> AgentEnd,
    mut verify: impl FnMut() -> VerifyEnd,
    mut on_exit: impl FnMut(i32, ExitClass),
) -> Outcome {
    let mut quality_retries = 0;
    for i in 1..=max_iter {
        if let Some(done) = before(i) {
            return done;
        }
        let end = agent(i);
        if let Some(why) = end.refused {
            // A later hop's refusal follows real work: that job did run.
            if i == 1 {
                note_refused();
            }
            on_exit(end.rc, ExitClass::Infra);
            return stop(RC_STOPPED, refused_reason(&why));
        }
        // Silence is blocked once (ADR-020): no verify, no next hop, the parent decides.
        if let Some(reason) = end.silent {
            on_exit(end.rc, ExitClass::Silent);
            return stop(RC_SILENT, reason);
        }
        let class = agent_class(end.rc, end.agent_ok);
        on_exit(end.rc, class);
        if class == ExitClass::Infra {
            return stop(RC_STOPPED, format!("infra: agent exited {}", end.rc));
        }
        let v = verify();
        match v.class {
            _ if v.rc == 0 => return stop(RC_DONE, String::new()),
            "product" => {
                if quality_retries >= 1 {
                    return stop(RC_STOPPED, "quality: verify failed; parent decides the next tier".into());
                }
                quality_retries += 1;
            }
            _ => return stop(RC_HOSTLAB, format!("verify blocked: {}", v.detail)),
        }
    }
    stop(RC_EXHAUSTED, "quality: verify failed; parent decides the next tier".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn ver(rc: i32, class: &'static str, detail: &str) -> VerifyEnd {
        VerifyEnd { rc, class, detail: detail.into() }
    }

    /// Guard, trust and boundary refusals all arrive as [`AgentEnd::refused`].
    #[test]
    fn only_a_refusal_before_any_agent_counts_as_refused() {
        let _home = crate::paths::TempHome::new();
        let end = |refused: bool| AgentEnd { rc: 0, agent_ok: false, silent: None, refused: refused.then(|| "untrusted".into()) };
        run(3, |i| end(i == 2), || ver(1, "product", ""), |_, _| {});
        assert!(!launch_refused(), "a later hop: the job ran");
        run(3, |_| end(true), || ver(0, "ok", ""), |_, _| {});
        assert!(launch_refused());
        note_ran();
        assert!(!launch_refused(), "a refused steer relaunch: an agent had started");
    }

    #[test]
    fn agent_class_table() {
        // (rc, agent-ok marker) -> class, as the bash loop.
        for (rc, ok, want) in [
            (0, false, ExitClass::Ok),
            (0, true, ExitClass::Ok),
            (1, false, ExitClass::Infra),
            (127, false, ExitClass::Infra),
            (1, true, ExitClass::Ok),
        ] {
            assert_eq!(agent_class(rc, ok), want, "rc {rc} ok {ok}");
        }
        let names: Vec<_> = [ExitClass::Ok, ExitClass::Infra, ExitClass::Quality, ExitClass::Steered, ExitClass::Silent, ExitClass::Killed]
            .map(ExitClass::as_str)
            .into();
        assert_eq!(names, ["ok", "infra", "quality", "steered", "silent", "killed"]);
    }

    /// One row: agent hops (rc, marker) then verify results, in order.
    fn drive(max: u32, agents: &[(i32, bool)], verifies: Vec<VerifyEnd>) -> (Outcome, Vec<(i32, ExitClass)>, u32) {
        let hops = Cell::new(0);
        let exits = RefCell::new(Vec::new());
        let mut verifies = verifies.into_iter();
        let out = run(
            max,
            |i| {
                hops.set(i);
                let (rc, agent_ok) = agents[(i as usize - 1).min(agents.len() - 1)];
                AgentEnd { rc, agent_ok, silent: None, refused: None }
            },
            || verifies.next().expect("verify ran more often than the row allows"),
            |rc, class| exits.borrow_mut().push((rc, class)),
        );
        (out, exits.into_inner(), hops.get())
    }

    #[test]
    fn crashed_agent_stops_infra_after_one_attempt() {
        let (out, exits, hops) = drive(10, &[(3, false)], vec![]);
        assert_eq!(out, Outcome { rc: 4, reason: "infra: agent exited 3".into() });
        assert_eq!(exits, [(3, ExitClass::Infra)]);
        assert_eq!(hops, 1);
    }

    #[test]
    fn a_refused_launch_stops_with_its_reason_and_a_real_127_does_not_change() {
        let refused = || AgentEnd { rc: 127, agent_ok: false, silent: None, refused: Some("trust: no".into()) };
        let out = run(10, |_| refused(), || panic!("nothing ran"), |_, _| {});
        assert_eq!(out, Outcome { rc: 4, reason: "infra: agent did not start: trust: no".into() });
        let (out, _, _) = drive(10, &[(127, false)], vec![]);
        assert_eq!(out.reason, "infra: agent exited 127");
    }

    #[test]
    fn marker_vouches_for_a_nonzero_exit() {
        let (out, exits, _) = drive(10, &[(1, true)], vec![ver(0, "ok", "")]);
        assert_eq!(out.rc, 0);
        assert_eq!(exits, [(1, ExitClass::Ok)]);
    }

    #[test]
    fn product_failure_retries_once_then_stops() {
        let (out, exits, hops) = drive(10, &[(0, false)], vec![ver(1, "product", "product"), ver(1, "product", "product")]);
        assert_eq!(out, Outcome { rc: 4, reason: "quality: verify failed; parent decides the next tier".into() });
        assert_eq!(exits.len(), 2);
        assert_eq!(hops, 2);
    }

    #[test]
    fn product_failure_then_green_is_done() {
        let (out, _, hops) = drive(10, &[(0, false)], vec![ver(1, "product", "product"), ver(0, "ok", "")]);
        assert_eq!(out, Outcome { rc: 0, reason: String::new() });
        assert_eq!(hops, 2);
    }

    #[test]
    fn hostlab_is_blocked_without_a_fix_hop() {
        let (out, _, hops) = drive(10, &[(0, false)], vec![ver(1, "hostlab", "lab-up")]);
        assert_eq!(out, Outcome { rc: 5, reason: "verify blocked: lab-up".into() });
        assert_eq!(hops, 1);
    }

    #[test]
    fn a_crash_on_the_retry_hop_is_infra_not_quality() {
        let (out, _, hops) = drive(10, &[(0, false), (2, false)], vec![ver(1, "product", "product")]);
        assert_eq!(out, Outcome { rc: 4, reason: "infra: agent exited 2".into() });
        assert_eq!(hops, 2);
    }

    #[test]
    fn single_iteration_exhausts_with_rc_1() {
        let (out, _, _) = drive(1, &[(0, false)], vec![ver(1, "product", "product")]);
        assert_eq!(out.rc, 1);
        assert!(out.reason.starts_with("quality:"));
    }
}

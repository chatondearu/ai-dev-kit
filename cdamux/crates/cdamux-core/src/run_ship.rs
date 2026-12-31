//! Ship pipeline of `cdamux run --issue N` (PLAN-681 slice 8, ADR-033 decision 6): from the
//! opened PR through the grounding verifier, the review gate by diff class, the CI watch and,
//! for a meta PR only, `cdamux merge`. A code PR ends `in-review`: the maintainer merges it.
//! The agents, `gh` and the merge sit behind [`Ship`], so the order and every stop are tested
//! with a stub.

use crate::grounding::{self, Verdict as Grounding};
use crate::pr_watch::{self, Ci};
use crate::run_loop::{RC_HOSTLAB, RC_STOPPED};
use crate::run_review::{self, DiffClass, ReviewCtx, ReviewEnd, RC_REVIEWED};
use std::path::Path;

/// What the pipeline touches outside its own logic.
pub trait Ship {
    /// Main checkout of the repo, canonical: the `repo` of the verdict events, which
    /// `cdamux merge` matches against its own.
    fn root(&self) -> &Path;
    /// The branch [`Ship::diff_class`] and the reviewer take the diff against.
    fn base_branch(&self) -> &str;
    /// One grounding verifier pass on the worktree.
    fn grounding(&self, wt: &Path) -> Grounding;
    /// One fix hop (agent, verify, push), true when it succeeded. `kind` is `grounding` or
    /// `review`; `round` is the review round that asked for it.
    fn fix(&self, wt: &Path, pr: u64, kind: &str, round: u32) -> bool;
    /// Where the steers of a fix hop are read (`None`: fix hops are not steerable).
    fn bind_steer(&self, _target: Option<crate::run_steer::Target>) {}
    /// Why the last fix or reviewer agent was refused at launch.
    fn refusal(&self) -> Option<String> {
        None
    }
    /// Log of an approving review that left points to card.
    fn review_cards(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// A second steer stopped a fix hop: the run ends with rc 4.
    fn steered_twice(&self) -> bool {
        false
    }
    fn diff_class(&self, wt: &Path) -> Result<DiffClass, String>;
    /// `headRefOid` of the PR as GitHub shows it; empty when unreadable.
    fn head(&self, pr: u64) -> String;
    /// One independent reviewer on the PR head (`round` 1 or 2 of this run, it names the log).
    fn review(&self, pr: u64, round: u32) -> ReviewEnd;
    /// `verify-gate` of the worktree, `Ok` when it is green or not declared (ADR-006).
    fn gate(&self, wt: &Path) -> Result<(), String>;
    fn watch(&self, pr: u64) -> pr_watch::Outcome;
    /// Every file of the PR is inside the ADR-016 allowlist.
    fn is_meta(&self, pr: u64) -> Result<bool, String>;
    /// `cdamux merge` of the PR: its exit code.
    fn merge(&self, pr: u64) -> u8;
}

/// Where the pipeline sits: the issue it ships and the PR it opened.
pub struct Ctx<'a> {
    pub run: Option<&'a str>,
    /// Task of the issue; the review task is its child.
    pub parent: Option<&'a str>,
    pub issue: u64,
    pub title: &'a str,
    pub pr: u64,
    pub wt: &'a Path,
    /// `ORCH_GRAPH_VERIFY`: the grounding verifier is part of the gate (default on).
    pub verifier: bool,
}

/// How the pipeline ended: the run rc (0 done, 1 blocked, 4 quality, 5 infra) and the
/// `done:` / `blocked:` line.
#[derive(Debug, PartialEq, Eq)]
pub struct Shipped {
    pub rc: i32,
    pub message: String,
}

fn done(message: String) -> Shipped {
    Shipped { rc: 0, message: format!("done: {message}") }
}

fn blocked(rc: i32, message: String) -> Shipped {
    Shipped { rc, message: format!("blocked: {message}") }
}

/// End of the CI watch of `pr`: `Ok(true)` merged by the maintainer meanwhile, `Ok(false)`
/// green and `MERGEABLE`, else why it is blocked.
pub fn ci_end(pr: u64, outcome: pr_watch::Outcome) -> Result<bool, String> {
    match outcome {
        pr_watch::Outcome::Merged => Ok(true),
        pr_watch::Outcome::Closed => Err(format!("PR #{pr} was closed")),
        pr_watch::Outcome::Ci { ci: Ci::Green, mergeable } => match mergeable.unwrap_or_default().as_str() {
            "MERGEABLE" => Ok(false),
            m => Err(format!("PR #{pr} is not mergeable (mergeable={})", if m.is_empty() { "UNKNOWN" } else { m })),
        },
        pr_watch::Outcome::Ci { ci: Ci::Red, .. } => Err(format!("CI checks failed for PR #{pr}")),
        pr_watch::Outcome::Ci { ci: Ci::None, .. } => {
            Err(format!("PR #{pr} has no checks (set ORCH_ALLOW_NO_CHECKS=1 or `orch: allow-no-checks` in AGENTS.md)"))
        }
        pr_watch::Outcome::Ci { ci: Ci::Timeout, .. } => Err(format!("CI checks of PR #{pr} still pending at ORCH_CI_TIMEOUT")),
    }
}

pub fn ship(host: &dyn Ship, cx: &Ctx) -> Shipped {
    let mut cards = String::new();
    let mut out = pipeline(host, cx, &mut cards);
    out.message.push_str(&cards);
    // The step that stopped the run only saw a failed agent: say why it never ran.
    match host.refusal() {
        Some(why) if out.rc != 0 => blocked(out.rc, crate::run_loop::refused_reason(&why)),
        _ => out,
    }
}

/// `cards` gets its note only once the gate accepts the approval: a stale or crashed review
/// leaves nothing to card.
fn pipeline(host: &dyn Ship, cx: &Ctx, cards: &mut String) -> Shipped {
    let pr = cx.pr;
    if cx.verifier {
        let mut v = host.grounding(cx.wt);
        if v == Grounding::NotGrounded {
            // `quality`: one retry at the same tier (ADR-024), then stop.
            v = if host.fix(cx.wt, pr, "grounding", 0) { host.grounding(cx.wt) } else { Grounding::NotGrounded };
        }
        match v {
            Grounding::Grounded => {}
            Grounding::NotGrounded => return blocked(RC_STOPPED, "quality: grounding verifier failed".into()),
            Grounding::Blocked(why) => return blocked(RC_HOSTLAB, why),
        }
    }

    let class = match host.diff_class(cx.wt) {
        Ok(c) => c,
        Err(e) => return blocked(1, format!("review: cannot read the diff: {e}")),
    };
    let rcx = ReviewCtx { repo: host.root(), run: cx.run, parent: cx.parent, issue: cx.issue, title: cx.title, pr: Some(pr), base: host.base_branch() };
    let out = run_review::gate(&rcx, &class, || host.head(pr), |round| host.review(pr, round), |round| host.fix(cx.wt, pr, "review", round));
    if out.rc != RC_REVIEWED {
        return blocked(1, out.reason);
    }
    *cards = run_review::cards_note(host.review_cards());

    // Once, after the review (fix hop included) and before the CI watch.
    if let Err(why) = host.gate(cx.wt) {
        return blocked(1, why);
    }

    match ci_end(pr, host.watch(pr)) {
        Ok(true) => return done(crate::run_issue::MERGED_REASON.into()),
        Ok(false) => {}
        Err(why) => return blocked(1, why),
    }

    // ADR-016: only a meta diff is merged here. An unreadable file list fails closed: not meta.
    if !host.is_meta(pr).unwrap_or(false) {
        return done(format!("PR #{pr} checks green, in-review (outside the ADR-016 allowlist)"));
    }
    match host.merge(pr) {
        0 => done(format!("PR #{pr} merged (ADR-016 allowlist)")),
        rc => blocked(1, format!("PR #{pr} not merged (cdamux merge exit {rc})")),
    }
}

/// `ORCH_GRAPH_VERIFY` as the verifier switch of the pipeline.
pub fn verifier_on() -> bool {
    grounding::verifier_enabled(std::env::var("ORCH_GRAPH_VERIFY").ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::read_since;
    use crate::paths::TempHome;
    use pr_watch::Outcome as Watched;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    /// Scripted host: every call is recorded in order.
    struct Fake {
        grounding: RefCell<VecDeque<Grounding>>,
        class: DiffClass,
        reviews: RefCell<VecDeque<ReviewEnd>>,
        fix_ok: bool,
        watch: Watched,
        meta: Result<bool, String>,
        merge_rc: u8,
        gate_ok: bool,
        refusal: Option<String>,
        cards: Option<std::path::PathBuf>,
        calls: RefCell<Vec<String>>,
        head: Cell<u32>,
    }

    impl Fake {
        fn new(class: DiffClass, meta: bool) -> Self {
            Self {
                grounding: RefCell::new([Grounding::Grounded].into()),
                class,
                reviews: RefCell::new([ReviewEnd { rc: 0, verdict: Some("approved\n".into()) }].into()),
                fix_ok: true,
                watch: Watched::Ci { ci: Ci::Green, mergeable: Some("MERGEABLE".into()) },
                meta: Ok(meta),
                merge_rc: 0,
                gate_ok: true,
                refusal: None,
                cards: None,
                calls: RefCell::default(),
                head: Cell::new(0),
            }
        }
        fn log(&self, c: &str) {
            self.calls.borrow_mut().push(c.into());
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl Ship for Fake {
        fn root(&self) -> &Path {
            Path::new("/r")
        }
        fn base_branch(&self) -> &str {
            "main"
        }
        fn refusal(&self) -> Option<String> {
            self.refusal.clone()
        }
        fn review_cards(&self) -> Option<std::path::PathBuf> {
            self.cards.clone()
        }
        fn grounding(&self, _: &Path) -> Grounding {
            self.log("verifier");
            let mut q = self.grounding.borrow_mut();
            if q.len() > 1 { q.pop_front().unwrap() } else { q.pop_front().unwrap_or(Grounding::Grounded) }
        }
        fn fix(&self, _: &Path, _: u64, kind: &str, round: u32) -> bool {
            self.log(&format!("fix:{kind}:{round}"));
            self.head.set(self.head.get() + 1);
            self.fix_ok
        }
        fn diff_class(&self, _: &Path) -> Result<DiffClass, String> {
            Ok(self.class.clone())
        }
        fn head(&self, _: u64) -> String {
            format!("sha{}", self.head.get())
        }
        fn review(&self, _: u64, round: u32) -> ReviewEnd {
            self.log(&format!("review:{round}"));
            self.reviews.borrow_mut().pop_front().expect("reviewer ran more often than the row allows")
        }
        fn gate(&self, _: &Path) -> Result<(), String> {
            self.log("gate");
            if self.gate_ok { Ok(()) } else { Err("verify-gate failed".into()) }
        }
        fn watch(&self, _: u64) -> Watched {
            self.log("watch");
            self.watch.clone()
        }
        fn is_meta(&self, _: u64) -> Result<bool, String> {
            self.meta.clone()
        }
        fn merge(&self, _: u64) -> u8 {
            self.log("merge");
            self.merge_rc
        }
    }

    fn cx<'a>(wt: &'a Path, verifier: bool) -> Ctx<'a> {
        Ctx { run: Some("r-1"), parent: None, issue: 757, title: "ship", pr: 9, wt, verifier }
    }

    fn run(f: &Fake, verifier: bool) -> Shipped {
        ship(f, &cx(Path::new("/wt"), verifier))
    }

    fn verdicts() -> Vec<(String, u64)> {
        let events = read_since(&crate::log::log_dir().unwrap(), 0);
        events
            .iter()
            .filter(|e| e["type"] == "review.verdict")
            .map(|e| (e["data"]["verdict"].as_str().unwrap().to_string(), e["data"]["pr"].as_u64().unwrap()))
            .collect()
    }

    #[test]
    fn a_docs_only_meta_pr_is_skipped_by_review_and_merged() {
        TempHome::with(|_| {
            let f = Fake::new(DiffClass::Small { lines: 12 }, true);
            let r = run(&f, true);
            assert_eq!(r, Shipped { rc: 0, message: "done: PR #9 merged (ADR-016 allowlist)".into() });
            assert_eq!(f.calls(), ["verifier", "gate", "watch", "merge"], "no reviewer on a small diff");
            assert_eq!(verdicts(), [("skipped".to_string(), 9)]);
        });
    }

    #[test]
    fn a_code_pr_ends_in_review_with_an_approved_verdict_and_no_merge() {
        TempHome::with(|_| {
            let f = Fake::new(DiffClass::Risk { path: "cdamux/crates/x.rs".into() }, false);
            let r = run(&f, true);
            assert_eq!(r.rc, 0);
            assert!(r.message.starts_with("done: PR #9 checks green, in-review"), "{}", r.message);
            assert_eq!(f.calls(), ["verifier", "review:1", "gate", "watch"]);
            assert_eq!(verdicts(), [("approved".to_string(), 9)]);
        });
    }

    #[test]
    fn the_end_message_names_the_log_that_holds_points_to_card() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Large { lines: 90 }, false);
            f.cards = Some("/wt/.orch/review-2.log".into());
            let r = run(&f, false);
            assert!(r.message.ends_with("; make board cards from `#### Cards` in /wt/.orch/review-2.log"), "{}", r.message);

            // An approval the gate records as `error` leaves nothing to card.
            let mut f = Fake::new(DiffClass::Large { lines: 90 }, false);
            f.cards = Some("/wt/.orch/review-1.log".into());
            f.reviews = RefCell::new([ReviewEnd { rc: 1, verdict: Some("approved".into()) }].into());
            let r = run(&f, false);
            assert!(!r.message.contains("Cards"), "{}", r.message);
        });
    }

    #[test]
    fn an_unreadable_file_list_is_not_a_meta_pr() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.meta = Err("gh failed".into());
            assert!(run(&f, false).message.contains("in-review"));
            assert!(!f.calls().contains(&"merge".to_string()));
        });
    }

    #[test]
    fn review_failures_stop_before_ci_and_are_not_quality() {
        TempHome::with(|_| {
            let cr = || ReviewEnd { rc: 0, verdict: Some("changes_requested".into()) };
            let mut f = Fake::new(DiffClass::Large { lines: 90 }, true);
            f.reviews = RefCell::new([cr(), cr()].into());
            let r = run(&f, false);
            assert_eq!(r, Shipped { rc: 1, message: "blocked: review: changes_requested".into() });
            assert_eq!(f.calls(), ["review:1", "fix:review:1", "review:2"], "one fix hop, one re-review");

            let mut f = Fake::new(DiffClass::Large { lines: 90 }, true);
            f.reviews = RefCell::new([ReviewEnd { rc: 0, verdict: None }].into());
            let r = run(&f, false);
            assert_eq!(r.rc, 1);
            assert!(r.message.starts_with("blocked: review: error"), "{}", r.message);
            assert_eq!(f.calls(), ["review:1"], "an error verdict gets no fix hop and no CI watch");
        });
    }

    #[test]
    fn a_changes_requested_review_fixed_then_approved_goes_on_to_ci() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Large { lines: 90 }, false);
            f.reviews = RefCell::new(
                [ReviewEnd { rc: 0, verdict: Some("changes_requested".into()) }, ReviewEnd { rc: 0, verdict: Some("approved".into()) }].into(),
            );
            assert_eq!(run(&f, false).rc, 0);
            assert_eq!(f.calls(), ["review:1", "fix:review:1", "review:2", "gate", "watch"]);
        });
    }

    #[test]
    fn a_red_gate_stops_before_ci_and_merge() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.gate_ok = false;
            assert_eq!(run(&f, false), Shipped { rc: 1, message: "blocked: verify-gate failed".into() });
            assert_eq!(f.calls(), ["gate"]);
        });
    }

    #[test]
    fn ci_outcomes_each_stop_the_merge() {
        TempHome::with(|_| {
            for (watch, want) in [
                (Watched::Ci { ci: Ci::Red, mergeable: None }, "blocked: CI checks failed for PR #9"),
                (Watched::Ci { ci: Ci::None, mergeable: None }, "blocked: PR #9 has no checks"),
                (Watched::Ci { ci: Ci::Timeout, mergeable: None }, "blocked: CI checks of PR #9 still pending"),
                (Watched::Ci { ci: Ci::Green, mergeable: Some("CONFLICTING".into()) }, "blocked: PR #9 is not mergeable (mergeable=CONFLICTING)"),
                (Watched::Closed, "blocked: PR #9 was closed"),
            ] {
                let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
                f.watch = watch.clone();
                let r = run(&f, false);
                assert_eq!(r.rc, 1, "{watch:?}");
                assert!(r.message.starts_with(want), "{watch:?}: {}", r.message);
                assert!(!f.calls().contains(&"merge".to_string()), "{watch:?}");
            }
            // The maintainer merged it during the watch: done, nothing to merge.
            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.watch = Watched::Merged;
            let r = run(&f, false);
            assert_eq!(r, Shipped { rc: 0, message: "done: merged by maintainer".into() });
            assert!(!f.calls().contains(&"merge".to_string()));
        });
    }

    #[test]
    fn a_refused_merge_is_blocked() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.merge_rc = 1;
            assert_eq!(run(&f, false), Shipped { rc: 1, message: "blocked: PR #9 not merged (cdamux merge exit 1)".into() });
        });
    }

    #[test]
    fn grounding_failure_gets_one_fix_hop_then_stops_as_quality() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.grounding = RefCell::new([Grounding::NotGrounded, Grounding::Grounded].into());
            assert_eq!(run(&f, true).rc, 0);
            assert_eq!(&f.calls()[..3], ["verifier", "fix:grounding:0", "verifier"]);

            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.grounding = RefCell::new([Grounding::NotGrounded, Grounding::NotGrounded].into());
            let r = run(&f, true);
            assert_eq!(r, Shipped { rc: RC_STOPPED, message: "blocked: quality: grounding verifier failed".into() });
            assert_eq!(f.calls(), ["verifier", "fix:grounding:0", "verifier"], "no review, no watch");

            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.grounding = RefCell::new([Grounding::Blocked("verifier prompt missing".into())].into());
            let r = run(&f, true);
            assert_eq!((r.rc, r.message.as_str()), (RC_HOSTLAB, "blocked: verifier prompt missing"));
            assert_eq!(f.calls(), ["verifier"], "a blocked verifier gets no fix hop");
        });
    }

    #[test]
    fn a_refused_fix_or_reviewer_launch_is_the_block_reason() {
        TempHome::with(|_| {
            let mut f = Fake::new(DiffClass::Small { lines: 1 }, true);
            f.grounding = RefCell::new([Grounding::NotGrounded].into());
            f.fix_ok = false;
            f.refusal = Some("trust: no".into());
            let r = run(&f, true);
            assert_eq!((r.rc, r.message.as_str()), (RC_STOPPED, "blocked: infra: agent did not start: trust: no"));
        });
    }

    #[test]
    fn a_disabled_verifier_is_not_run() {
        TempHome::with(|_| {
            let f = Fake::new(DiffClass::Small { lines: 1 }, true);
            assert_eq!(run(&f, false).rc, 0);
            assert!(!f.calls().contains(&"verifier".to_string()));
        });
    }
}

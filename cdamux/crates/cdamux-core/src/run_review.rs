//! Review as a task kind (PLAN-681 slice 1, ADR-033 decisions 1-2, ADR-006): the port of
//! `orch_review_gate` and `orch_review_run`. A `task.create kind=review` child of the issue
//! task, a `review.verdict` event that carries the head `sha` it judged, and a diff class that
//! skips the independent reviewer on small, low-risk diffs. The agent runs and the head read
//! are closures, so the gate is tested with stubs; the caller wires the real launch.

use crate::log::{emit, NewEvent};
use crate::run_loop::Outcome;
use crate::run_prep::{git, render_prompt};
use crate::task::{self, NewTask};
use crate::tiers::resolve_tier;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Gate rc: approved or skipped.
pub const RC_REVIEWED: i32 = 0;
/// Gate rc: blocked, the reason says why.
pub const RC_BLOCKED: i32 = 1;

/// Review rounds: one review, one fix hop, one re-review (ADR-006 decision 1).
const ROUNDS: u32 = 2;

const DEFAULT_MIN_LINES: u64 = 50;
/// A path is a risk path when it equals one of these, or has it as a leading or inner
/// directory: `scripts` covers `scripts/` and `skills/x/scripts/`, `hooks` covers hook dirs.
const DEFAULT_RISK_PATHS: [&str; 4] = ["cdamux/crates", "scripts", ".github", "hooks"];

/// Thresholds of the diff class (config; the defaults are ADR-033 decision 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewConfig {
    /// An independent reviewer runs on more changed lines than this.
    pub min_lines: u64,
    pub risk_paths: Vec<String>,
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self { min_lines: DEFAULT_MIN_LINES, risk_paths: DEFAULT_RISK_PATHS.map(String::from).into() }
    }
}

impl ReviewConfig {
    /// `ORCH_REVIEW_MIN_LINES` and `ORCH_REVIEW_RISK_PATHS` (comma separated) over the defaults.
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(n) = std::env::var("ORCH_REVIEW_MIN_LINES").ok().and_then(|v| v.trim().parse().ok()) {
            cfg.min_lines = n;
        }
        if let Ok(v) = std::env::var("ORCH_REVIEW_RISK_PATHS") {
            let paths: Vec<String> = v.split(',').map(|p| p.trim().trim_matches('/').to_string()).filter(|p| !p.is_empty()).collect();
            if !paths.is_empty() {
                cfg.risk_paths = paths;
            }
        }
        cfg
    }
}

/// What the diff asks of the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffClass {
    /// At or below the threshold and no risk path: the reviewer is skipped.
    Small { lines: u64 },
    /// Above the threshold.
    Large { lines: u64 },
    /// Touches a risk path, whatever its size.
    Risk { path: String },
}

impl DiffClass {
    pub fn needs_review(&self) -> bool {
        !matches!(self, Self::Small { .. })
    }

    /// The `reason` of the `review.verdict` event.
    pub fn reason(&self) -> String {
        match self {
            Self::Small { lines } => format!("small diff ({lines} lines, no risk path)"),
            Self::Large { lines } => format!("large diff ({lines} lines)"),
            Self::Risk { path } => format!("risk path {path}"),
        }
    }
}

fn on_risk_path(path: &str, risk: &str) -> bool {
    path == risk || path.starts_with(&format!("{risk}/")) || path.contains(&format!("/{risk}/"))
}

/// Class of a diff given as `(path, changed lines)` rows. A risk path wins over the line count.
pub fn classify(files: &[(String, u64)], cfg: &ReviewConfig) -> DiffClass {
    for (path, _) in files {
        if cfg.risk_paths.iter().any(|r| on_risk_path(path, r)) {
            return DiffClass::Risk { path: path.clone() };
        }
    }
    let lines = files.iter().fold(0u64, |n, (_, l)| n.saturating_add(*l));
    if lines > cfg.min_lines {
        DiffClass::Large { lines }
    } else {
        DiffClass::Small { lines }
    }
}

/// Rows of `git diff --numstat --no-renames`. A binary file (`-`) counts as above any
/// threshold: it cannot be skimmed.
pub fn parse_numstat(text: &str) -> Vec<(String, u64)> {
    text.lines()
        .filter_map(|l| {
            let mut c = l.splitn(3, '\t');
            let (added, deleted, path) = (c.next()?, c.next()?, c.next()?);
            let lines = match (added.parse::<u64>(), deleted.parse::<u64>()) {
                (Ok(a), Ok(d)) => a + d,
                _ => u64::MAX,
            };
            Some((path.to_string(), lines))
        })
        .collect()
}

/// Changed files of `base...HEAD` in `wt`.
pub fn diff_files(wt: &Path, base: &str) -> Result<Vec<(String, u64)>, String> {
    git(wt, &["diff", "--numstat", "--no-renames", &format!("{base}...HEAD")]).map(|t| parse_numstat(&t))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Skipped,
    /// The reviewer asks "simplify?": the design keeps producing cases. Blocked for the
    /// maintainer, no fix hop.
    Simplify,
    /// The review could not finish: no verdict, an unreadable one, a crashed reviewer or a
    /// stale sha. Blocked at once, no fix hop (ADR-006 amendment 2026-12-20).
    Error,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::ChangesRequested => "changes_requested",
            Self::Skipped => "skipped",
            Self::Simplify => "simplify",
            Self::Error => "error",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Approved, Self::ChangesRequested, Self::Skipped, Self::Simplify, Self::Error].into_iter().find(|v| v.as_str() == s)
    }
}

/// One reviewer run, as the caller measured it.
pub struct ReviewEnd {
    pub rc: i32,
    /// Content of the verdict file, `None` when the reviewer wrote none.
    pub verdict: Option<String>,
}

/// The verdict of a reviewer run: only the verdict file counts, never stdout (M14), and a
/// reviewer that crashed (M11) or wrote anything but one verdict word is a review error.
/// `skipped` is the gate's own word: a reviewer cannot write it.
fn read_verdict(end: &ReviewEnd) -> Verdict {
    if end.rc != 0 {
        return Verdict::Error;
    }
    match end.verdict.as_deref().map(|v| v.split_whitespace().collect::<String>()).as_deref().and_then(Verdict::parse) {
        Some(v @ (Verdict::Approved | Verdict::ChangesRequested | Verdict::Simplify)) => v,
        _ => Verdict::Error,
    }
}

/// What an end message adds when an approval left points to card: nothing else creates them.
pub fn cards_note(log: Option<PathBuf>) -> String {
    log.map_or_else(String::new, |l| format!("; make board cards from `#### Cards` in {}", l.display()))
}

/// The review round a reviewer of `head` is in: one more than the earlier heads of the PR
/// that asked for changes since its last passing verdict. A second review of the same head
/// is not a new round, so running it again never relaxes what blocks.
pub fn review_round(events: &[Value], repo: &str, pr: u64, head: &str) -> usize {
    let mut asked = std::collections::HashSet::new();
    for e in events.iter().filter(|e| e["type"] == "review.verdict" && e["repo"] == repo && e["data"]["pr"] == pr) {
        match e["data"]["verdict"].as_str().and_then(Verdict::parse) {
            Some(Verdict::Approved | Verdict::Skipped) => asked.clear(),
            Some(Verdict::ChangesRequested | Verdict::Simplify) => {
                asked.extend(e["data"]["sha"].as_str());
            }
            Some(Verdict::Error) | None => {}
        }
    }
    asked.remove(head);
    asked.len() + 1
}

/// Where the gate sits: the issue task it hangs under and what the reviewer prompt names.
pub struct ReviewCtx<'a> {
    pub repo: &'a Path,
    pub run: Option<&'a str>,
    /// Task of the issue under review; the review task is its child.
    pub parent: Option<&'a str>,
    pub issue: u64,
    pub title: &'a str,
    /// The PR under review: `cdamux merge` finds the verdict by it.
    pub pr: Option<u64>,
    /// The branch the judged diff was taken against: a PR retargeted since shows another diff.
    pub base: &'a str,
}

fn emit_verdict(ctx: &ReviewCtx, task: &str, verdict: Verdict, sha: &str, round: u32, reason: &str) {
    let data = json!({"verdict": verdict.as_str(), "sha": sha, "base": ctx.base, "round": round, "reason": reason, "issue": ctx.issue, "pr": ctx.pr});
    let mut ev = NewEvent::new("review.verdict", data).client("cdamux-run");
    ev.task = Some(task.to_string());
    ev.run = ctx.run.map(str::to_string);
    ev.repo = Some(ctx.repo.display().to_string());
    emit(ev);
}

/// A verdict recorded without a reviewer run: a rebase that keeps one, or a diff whose content
/// the caller checked itself.
pub(crate) fn record_verdict(repo: &Path, pr: u64, verdict: Verdict, (sha, base): (&str, &str), reason: &str, client: &str) {
    let data = json!({"verdict": verdict.as_str(), "sha": sha, "base": base, "reason": reason, "pr": pr});
    let mut ev = NewEvent::new("review.verdict", data).client(client);
    ev.repo = Some(repo.display().to_string());
    emit(ev);
}

fn set_status(task: &str, status: &str) {
    let mut f = Map::new();
    f.insert("status".into(), json!(status));
    let _ = task::update(task, f);
}

/// The review gate. `head()` reads the PR head sha, `review(round)` runs one reviewer (a
/// fresh agent on the rendered `reviewer.md`, worktree at that head) and `fix(round)` one
/// fix hop, true when it succeeded. Rc [`RC_REVIEWED`] on `approved` or `skipped`, else
/// [`RC_BLOCKED`] with the reason; a review outcome is not an ADR-024 failure class.
pub fn gate(
    ctx: &ReviewCtx,
    class: &DiffClass,
    mut head: impl FnMut() -> String,
    mut review: impl FnMut(u32) -> ReviewEnd,
    mut fix: impl FnMut(u32) -> bool,
) -> Outcome {
    let blocked = |reason: &str| Outcome { rc: RC_BLOCKED, reason: reason.to_string() };
    let mut extra = Map::new();
    extra.insert("kind".into(), json!("review"));
    extra.insert("tier".into(), json!(resolve_tier("reviewer", None, None)));
    let created = task::create(NewTask {
        title: format!("review #{}: {}", ctx.issue, ctx.title),
        // 0 is a foam-only slug: no GitHub issue.
        github_issue: Some(ctx.issue).filter(|n| *n > 0),
        run: ctx.run.map(str::to_string),
        repo: Some(ctx.repo.display().to_string()),
        parent: ctx.parent.map(str::to_string),
        extra,
        ..NewTask::default()
    });
    // The log is fail-open for the run; the gate is not: no task, no verdict, blocked.
    let Ok(task) = created else { return blocked("review: cannot create the review task") };

    if !class.needs_review() {
        emit_verdict(ctx, &task, Verdict::Skipped, &head(), 0, &class.reason());
        set_status(&task, "skipped");
        return Outcome { rc: RC_REVIEWED, reason: String::new() };
    }
    set_status(&task, "running");
    let out = (|| {
        for round in 1..=ROUNDS {
            // The sha is read before the reviewer starts: it judged that head.
            let judged = head();
            let end = review(round);
            let mut verdict = read_verdict(&end);
            let mut reason = class.reason();
            if verdict != Verdict::Error && head() != judged {
                (verdict, reason) = (Verdict::Error, "stale: the head moved while the reviewer ran".into());
            }
            emit_verdict(ctx, &task, verdict, &judged, round, &reason);
            match verdict {
                Verdict::Approved => return Outcome { rc: RC_REVIEWED, reason: String::new() },
                Verdict::Error => return blocked("review: error — reviewer wrote no current verdict"),
                Verdict::Simplify => return blocked("review: simplify? — the maintainer decides on the design"),
                _ if round == ROUNDS => return blocked("review: changes_requested"),
                _ if !fix(round) => return blocked("review fix iteration failed"),
                _ => {}
            }
        }
        blocked("review: changes_requested")
    })();
    set_status(&task, if out.rc == RC_REVIEWED { "done" } else { "failed" });
    out
}

/// The verdict that counts for `task` at `head`: its latest `review.verdict`, or `None`
/// (missing) when there is none or it judged another sha (`cdamux merge`, ADR-033 decision 6).
pub fn current_verdict(events: &[Value], task: &str, head: &str) -> Option<Verdict> {
    let last = events.iter().rev().find(|e| e["type"] == "review.verdict" && e["task"] == task)?;
    (last["data"]["sha"] == head).then(|| Verdict::parse(last["data"]["verdict"].as_str()?)).flatten()
}

/// How the recorded review of a PR stands against its head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrVerdict {
    /// The latest verdict of the PR judged this head.
    Current(Verdict),
    /// The latest verdict judged another sha (a push or a rebase since).
    Stale { judged: String },
    /// It judged this head against another base branch (a retarget since), or names none.
    Retargeted { judged: String, base: String },
    Missing,
}

/// The latest `review.verdict` of `pr` in `repo` against `head` and the PR's `base` branch.
pub fn pr_verdict(events: &[Value], repo: &str, pr: u64, head: &str, base: &str) -> PrVerdict {
    let last = events.iter().rev().find(|e| e["type"] == "review.verdict" && e["repo"] == repo && e["data"]["pr"] == pr);
    let Some(last) = last else { return PrVerdict::Missing };
    let judged_base = last["data"]["base"].as_str().unwrap_or("");
    match last["data"]["sha"].as_str() {
        Some(sha) if sha != head => PrVerdict::Stale { judged: sha.to_string() },
        Some(_) if judged_base != base => PrVerdict::Retargeted { judged: judged_base.to_string(), base: base.to_string() },
        Some(_) => last["data"]["verdict"].as_str().and_then(Verdict::parse).map_or(PrVerdict::Missing, PrVerdict::Current),
        None => PrVerdict::Missing,
    }
}

/// `cdamux merge` rule (ADR-033 decision 6): `approved` and `skipped` for the head allow the
/// merge; everything else refuses, with the reason.
pub fn merge_allowed(v: &PrVerdict, pr: u64, head: &str) -> Result<(), String> {
    let short = |s: &str| s.get(..7).unwrap_or(s).to_string();
    match v {
        PrVerdict::Current(Verdict::Approved | Verdict::Skipped) => Ok(()),
        PrVerdict::Current(other) => Err(format!("review verdict of PR #{pr} is {}", other.as_str())),
        PrVerdict::Stale { judged } => Err(format!("review verdict of PR #{pr} is stale (judged {}, head is {})", short(judged), short(head))),
        PrVerdict::Retargeted { judged, base } => {
            let judged = if judged.is_empty() { "an unrecorded base" } else { judged };
            Err(format!("review verdict of PR #{pr} is for another diff (judged against {judged}, the base is now {base})"))
        }
        PrVerdict::Missing => Err(format!("no review verdict for PR #{pr}")),
    }
}

/// The reviewer prompt, from `reviewer.md`. A missing or unreadable template fails closed.
pub fn render_reviewer_prompt(template: &Path, vars: &[(&str, &str)]) -> Result<String, String> {
    std::fs::read_to_string(template)
        .map(|t| render_prompt(&t, vars))
        .map_err(|e| format!("review: reviewer prompt missing: {}: {e}", template.display()))
}

/// A throwaway worktree of `repo` at `sha` for the reviewer: it reads the PR head, never the
/// worker's branch checkout, and a leftover one is replaced.
pub fn reviewer_worktree(repo: &Path, id: &str, sha: &str) -> Result<PathBuf, String> {
    let path = repo.join(".orch/worktrees").join(format!("{id}-review"));
    let p = path.to_string_lossy().into_owned();
    let _ = git(repo, &["worktree", "remove", "--force", &p]);
    let _ = std::fs::remove_dir_all(&path);
    let _ = crate::prune_worktrees(repo, false);
    crate::orch_dir::create(&repo.join(".orch/worktrees")).map_err(|e| e.to_string())?;
    // No hook of a hooks dir tracked in the repo runs on the head being judged.
    git(repo, &["-c", "core.hooksPath=/dev/null", "worktree", "add", "--detach", &p, sha]).map(|_| path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::read_since;
    use crate::paths::TempHome;
    use crate::task::Tasks;
    use std::cell::{Cell, RefCell};

    fn files(rows: &[(&str, u64)]) -> Vec<(String, u64)> {
        rows.iter().map(|(p, l)| (p.to_string(), *l)).collect()
    }

    #[test]
    fn diff_class_threshold_and_risk_paths() {
        let cfg = ReviewConfig::default();
        // (changed files, review?) — the threshold is exclusive: 50 lines is still small.
        for (rows, review) in [
            (vec![("doc/a.md", 50)], false),
            (vec![("doc/a.md", 30), ("foam/b.md", 21)], true),
            (vec![("doc/a.md", 1)], false),
            (vec![], false),
            (vec![("cdamux/crates/cdamux-core/src/x.rs", 1)], true),
            (vec![("scripts/verify.sh", 1)], true),
            (vec![(".github/workflows/ci.yml", 1)], true),
            (vec![("skills/core/cda-dev/scripts/lib/loop.sh", 1)], true),
            (vec![("skills/core/cda-hook/hooks/pre.sh", 1)], true),
            // A name that only contains a risk word is not a risk path.
            (vec![("doc/scripts-notes.md", 1), ("doc/hooks.md", 1)], false),
            (vec![("cdamux/docs/a.md", 1)], false),
            // A binary file cannot be skimmed.
            (vec![("doc/logo.png", u64::MAX)], true),
        ] {
            assert_eq!(classify(&files(&rows), &cfg).needs_review(), review, "{rows:?}");
        }
        assert_eq!(classify(&files(&[("doc/a.md", 80), ("scripts/x.sh", 1)]), &cfg), DiffClass::Risk { path: "scripts/x.sh".into() });
        assert_eq!(classify(&files(&[("doc/a.md", 80)]), &cfg), DiffClass::Large { lines: 80 });
        let tight = ReviewConfig { min_lines: 5, risk_paths: vec!["doc".into()] };
        assert!(classify(&files(&[("doc/a.md", 1)]), &tight).needs_review());
        assert!(classify(&files(&[("x/a.md", 6)]), &tight).needs_review());
    }

    #[test]
    fn numstat_counts_added_plus_deleted_and_flags_binaries() {
        let rows = parse_numstat("3\t2\tsrc/a.rs\n-\t-\tlogo.png\n0\t7\tdoc/b md\n");
        assert_eq!(rows, files(&[("src/a.rs", 5), ("logo.png", u64::MAX), ("doc/b md", 7)]));
    }

    #[test]
    fn config_reads_env() {
        let _env = crate::paths::env_lock();
        std::env::set_var("ORCH_REVIEW_MIN_LINES", "10");
        std::env::set_var("ORCH_REVIEW_RISK_PATHS", "infra/, db");
        let cfg = ReviewConfig::from_env();
        std::env::remove_var("ORCH_REVIEW_MIN_LINES");
        std::env::remove_var("ORCH_REVIEW_RISK_PATHS");
        assert_eq!(cfg, ReviewConfig { min_lines: 10, risk_paths: vec!["infra".into(), "db".into()] });
    }

    fn end(rc: i32, verdict: Option<&str>) -> ReviewEnd {
        ReviewEnd { rc, verdict: verdict.map(str::to_string) }
    }

    #[test]
    fn verdict_comes_only_from_the_file() {
        // The translated cases of `test_loop.sh` test 8.
        for (e, want) in [
            (end(0, None), Verdict::Error),
            (end(0, Some("approved\n")), Verdict::Approved),
            (end(0, Some("changes_requested\n")), Verdict::ChangesRequested),
            (end(0, Some("error\n")), Verdict::Error),
            (end(0, Some("simplify\n")), Verdict::Simplify),
            (end(1, Some("approved\n")), Verdict::Error),
            (end(0, Some("REVIEW: approved")), Verdict::Error),
            (end(0, Some("skipped")), Verdict::Error),
            (end(0, Some("")), Verdict::Error),
        ] {
            assert_eq!(read_verdict(&e), want, "rc {} {:?}", e.rc, e.verdict);
        }
    }

    fn ctx() -> ReviewCtx<'static> {
        ReviewCtx { repo: Path::new("/r"), run: Some("r-1"), parent: None, issue: 750, title: "review kind", pr: Some(9), base: "main" }
    }

    /// The verdict table of `cdamux merge`: approved and skipped for the head pass; the
    /// rest refuse, with the reason.
    #[test]
    fn merge_verdict_table() {
        let ev = |pr: u64, verdict: &str, sha: &str| {
            json!({"type": "review.verdict", "repo": "/r", "data": {"verdict": verdict, "sha": sha, "base": "main", "pr": pr}})
        };
        let head = "aaaaaaa1111";
        let at = |log: &[Value]| {
            let v = pr_verdict(log, "/r", 9, head, "main");
            merge_allowed(&v, 9, head)
        };
        assert_eq!(at(&[ev(9, "approved", head)]), Ok(()));
        assert_eq!(at(&[ev(9, "skipped", head)]), Ok(()));
        assert_eq!(at(&[ev(9, "changes_requested", head)]), Err("review verdict of PR #9 is changes_requested".into()));
        assert_eq!(at(&[ev(9, "error", head)]), Err("review verdict of PR #9 is error".into()));
        assert_eq!(at(&[]), Err("no review verdict for PR #9".into()));
        // Another PR, or another repo, is not this PR's verdict.
        assert_eq!(at(&[ev(8, "approved", head)]), Err("no review verdict for PR #9".into()));
        let other_repo = json!({"type": "review.verdict", "repo": "/x", "data": {"verdict": "approved", "sha": head, "base": "main", "pr": 9}});
        assert_eq!(at(&[other_repo]), Err("no review verdict for PR #9".into()));
        // A verdict that names no base cannot show which diff it judged.
        let no_base = json!({"type": "review.verdict", "repo": "/r", "data": {"verdict": "approved", "sha": head, "pr": 9}});
        assert_eq!(
            at(&[no_base]),
            Err("review verdict of PR #9 is for another diff (judged against an unrecorded base, the base is now main)".into())
        );
        // A push or a rebase moved the head: the approval is stale.
        assert_eq!(
            at(&[ev(9, "approved", "bbbbbbb2222")]),
            Err("review verdict of PR #9 is stale (judged bbbbbbb, head is aaaaaaa)".into())
        );
        // The latest verdict wins: a fix hop and a new approval clear an earlier request.
        assert_eq!(at(&[ev(9, "changes_requested", "bbbbbbb2222"), ev(9, "approved", head)]), Ok(()));
        assert!(at(&[ev(9, "approved", head), ev(9, "changes_requested", head)]).is_err());
    }

    /// Drive the gate: `verdicts` are the reviewer's answers in order, `heads` the shas
    /// `head()` returns in order (the last one repeats). Returns the outcome, the review
    /// and fix counts, and the log events.
    fn drive(class: DiffClass, verdicts: Vec<ReviewEnd>, heads: &[&str], fix_ok: bool) -> (Outcome, u32, u32, Vec<Value>, Tasks) {
        let (reviews, fixes, reads) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let queue = RefCell::new(verdicts.into_iter());
        let out = gate(
            &ctx(),
            &class,
            || {
                reads.set(reads.get() + 1);
                heads[(reads.get() - 1).min(heads.len() - 1)].to_string()
            },
            |_| {
                reviews.set(reviews.get() + 1);
                queue.borrow_mut().next().expect("reviewer ran more often than the row allows")
            },
            |_| {
                fixes.set(fixes.get() + 1);
                fix_ok
            },
        );
        let events = read_since(&crate::log::log_dir().unwrap(), 0);
        let tasks = Tasks::fold(&events);
        (out, reviews.get(), fixes.get(), events, tasks)
    }

    fn verdicts(events: &[Value]) -> Vec<(String, String)> {
        events
            .iter()
            .filter(|e| e["type"] == "review.verdict")
            .map(|e| (e["data"]["verdict"].as_str().unwrap().into(), e["data"]["sha"].as_str().unwrap().into()))
            .collect()
    }

    #[test]
    fn approved_first_round_makes_a_review_task_and_one_verdict() {
        TempHome::with(|_| {
            let (out, reviews, fixes, events, tasks) = drive(DiffClass::Large { lines: 90 }, vec![end(0, Some("approved"))], &["aaa"], true);
            assert_eq!(out, Outcome { rc: 0, reason: String::new() });
            assert_eq!((reviews, fixes), (1, 0));
            assert_eq!(verdicts(&events), [("approved".into(), "aaa".into())]);
            let t = tasks.tasks.values().next().unwrap();
            assert_eq!((t.status.as_str(), t.github_issue), ("done", Some(750)));
            let create = events.iter().find(|e| e["type"] == "task.create").unwrap();
            // The kind carries its floor (`large`, ADR-024 §4): `resolve_tier` owns the rule.
            let tier = resolve_tier("reviewer", None, None);
            assert_eq!((create["data"]["kind"].as_str(), create["data"]["tier"].as_str()), (Some("review"), Some(tier.as_str())));
        });
    }

    #[test]
    fn small_diff_is_skipped_with_its_class_as_reason() {
        TempHome::with(|_| {
            let (out, reviews, _, events, tasks) = drive(DiffClass::Small { lines: 12 }, vec![], &["aaa"], true);
            assert_eq!((out.rc, reviews), (0, 0), "no reviewer ran");
            assert_eq!(verdicts(&events), [("skipped".into(), "aaa".into())]);
            let v = events.iter().find(|e| e["type"] == "review.verdict").unwrap();
            assert_eq!(v["data"]["reason"], "small diff (12 lines, no risk path)");
            assert_eq!(tasks.tasks.values().next().unwrap().status, "skipped");
        });
    }

    #[test]
    fn changes_requested_gets_one_fix_hop_then_blocks() {
        TempHome::with(|_| {
            let cr = || end(0, Some("changes_requested"));
            let (out, reviews, fixes, events, tasks) = drive(DiffClass::Large { lines: 90 }, vec![cr(), cr()], &["a1", "a1", "a2", "a2"], true);
            assert_eq!(out, Outcome { rc: 1, reason: "review: changes_requested".into() });
            assert_eq!((reviews, fixes), (2, 1));
            assert_eq!(verdicts(&events), [("changes_requested".into(), "a1".into()), ("changes_requested".into(), "a2".into())]);
            assert_eq!(tasks.tasks.values().next().unwrap().status, "failed");
        });
    }

    #[test]
    fn changes_requested_then_approved_after_the_fix() {
        TempHome::with(|_| {
            let (out, reviews, fixes, _, tasks) =
                drive(DiffClass::Large { lines: 90 }, vec![end(0, Some("changes_requested")), end(0, Some("approved"))], &["a1"], true);
            assert_eq!((out.rc, reviews, fixes), (0, 2, 1));
            assert_eq!(tasks.tasks.values().next().unwrap().status, "done");
        });
    }

    #[test]
    fn failed_fix_hop_blocks_without_a_second_review() {
        TempHome::with(|_| {
            let (out, reviews, _, _, _) = drive(DiffClass::Large { lines: 90 }, vec![end(0, Some("changes_requested"))], &["a1"], false);
            assert_eq!(out, Outcome { rc: 1, reason: "review fix iteration failed".into() });
            assert_eq!(reviews, 1);
        });
    }

    #[test]
    fn simplify_blocks_at_once_with_no_fix_hop_and_refuses_the_merge() {
        TempHome::with(|_| {
            let (out, reviews, fixes, events, tasks) = drive(DiffClass::Large { lines: 90 }, vec![end(0, Some("simplify"))], &["a1"], true);
            assert_eq!(out.rc, 1);
            assert!(out.reason.starts_with("review: simplify?"), "{}", out.reason);
            assert_eq!((reviews, fixes), (1, 0));
            assert_eq!(verdicts(&events), [("simplify".into(), "a1".into())]);
            assert_eq!(tasks.tasks.values().next().unwrap().status, "failed");
        });
        let v = PrVerdict::Current(Verdict::Simplify);
        assert_eq!(merge_allowed(&v, 9, "a1"), Err("review verdict of PR #9 is simplify".into()));
    }

    #[test]
    fn a_round_is_a_new_head_after_changes_were_asked() {
        let ev = |pr: u64, verdict: &str, sha: &str| json!({"type": "review.verdict", "repo": "/r", "data": {"verdict": verdict, "sha": sha, "pr": pr}});
        let cr = |sha: &str| ev(9, "changes_requested", sha);
        for (log, head, want) in [
            (vec![], "a1", 1),
            (vec![cr("a1")], "a2", 2),
            // The same head again, or a review that could not finish, is not a round.
            (vec![cr("a1")], "a1", 1),
            (vec![ev(9, "error", "a1")], "a2", 1),
            (vec![cr("a1"), cr("a1")], "a2", 2),
            (vec![cr("a1"), ev(9, "simplify", "a2")], "a3", 3),
            // Another PR does not count; a passing verdict starts over.
            (vec![ev(8, "changes_requested", "a1")], "a2", 1),
            (vec![cr("a1"), ev(9, "approved", "a2")], "a3", 1),
        ] {
            assert_eq!(review_round(&log, "/r", 9, head), want, "{log:?} at {head}");
        }
    }

    #[test]
    fn no_verdict_is_an_error_with_no_fix_hop() {
        TempHome::with(|_| {
            let (out, reviews, fixes, events, _) = drive(DiffClass::Risk { path: "scripts/x.sh".into() }, vec![end(0, None)], &["a1"], true);
            assert_eq!(out.rc, 1);
            assert!(out.reason.starts_with("review: error"), "{}", out.reason);
            assert_eq!((reviews, fixes), (1, 0));
            assert_eq!(verdicts(&events), [("error".into(), "a1".into())]);
        });
    }

    #[test]
    fn a_verdict_for_an_older_sha_is_stale_and_counts_as_missing() {
        TempHome::with(|_| {
            // The head moved while the reviewer ran: its `approved` is for sha a1, not a2.
            let (out, _, fixes, events, _) = drive(DiffClass::Large { lines: 90 }, vec![end(0, Some("approved"))], &["a1", "a2"], true);
            assert_eq!(out.rc, 1, "a stale approval does not pass the gate");
            assert_eq!(fixes, 0);
            assert_eq!(verdicts(&events), [("error".into(), "a1".into())]);
        });
        // The merge-side read: the same rule on the recorded verdict.
        let ev = |task: &str, verdict: &str, sha: &str| json!({"type": "review.verdict", "task": task, "data": {"verdict": verdict, "sha": sha}});
        let log = [ev("t1", "changes_requested", "a1"), ev("t1", "approved", "a1"), ev("t2", "approved", "zz")];
        assert_eq!(current_verdict(&log, "t1", "a1"), Some(Verdict::Approved), "the latest verdict of the task wins");
        assert_eq!(current_verdict(&log, "t1", "a2"), None, "the head moved: missing");
        assert_eq!(current_verdict(&log, "t3", "a1"), None, "no verdict: missing");
    }

    #[test]
    fn missing_template_fails_closed_and_known_keys_render() {
        let d = std::env::temp_dir().join(format!("cdamux-run-review-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let err = render_reviewer_prompt(&d.join("nope.md"), &[]).unwrap_err();
        assert!(err.starts_with("review: reviewer prompt missing"), "{err}");
        std::fs::write(d.join("r.md"), "Review #{{ISSUE}} in {{WORKTREE}} {{VERDICT_FILE}}").unwrap();
        let out = render_reviewer_prompt(&d.join("r.md"), &[("ISSUE", "750"), ("WORKTREE", "/wt")]).unwrap();
        assert_eq!(out, "Review #750 in /wt N/A");
    }

    #[test]
    fn reviewer_worktree_sits_at_the_given_sha_and_moves_with_it() {
        let d = std::env::temp_dir().join(format!("cdamux-run-review-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for a in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"]] {
            git(&d, a).unwrap();
        }
        let commit = |n: &str| {
            std::fs::write(d.join("f"), n).unwrap();
            git(&d, &["add", "f"]).unwrap();
            git(&d, &["commit", "-qm", n]).unwrap();
            git(&d, &["rev-parse", "HEAD"]).unwrap()
        };
        let (first, second) = (commit("one"), commit("two"));
        let wt = reviewer_worktree(&d, "750", &first).unwrap();
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]).unwrap(), first);
        let wt = reviewer_worktree(&d, "750", &second).unwrap();
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]).unwrap(), second);
        assert_eq!(std::fs::read_to_string(wt.join("f")).unwrap(), "two");
    }
}

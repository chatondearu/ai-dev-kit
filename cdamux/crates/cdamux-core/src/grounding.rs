//! Grounding verifier and integrator as task kinds of `cdamux run` (PLAN-681 slice 2,
//! ADR-006 decisions 2 and 6, ADR-024 §2, ADR-029). Port of `orch_graph_verifier_pass`,
//! `orch_integrator_agent_run` and `orch_graph_integrator_run` of the former bash harness. The agent
//! is a closure, so both roles are tested with stubs; the caller wires the real launch.
//!
//! A verifier failure is the `quality` class: the run loop gives it one retry at the same
//! tier and then stops rc 4, and never raises the tier. A missing template blocks (fail
//! closed), for the integrator too.

use crate::run_loop::{ExitClass, VerifyEnd};
use crate::run_prep::{git, render_prompt};
use crate::task::{self, NewTask};
use serde_json::{json, Map};
use std::io;
use std::path::{Path, PathBuf};

pub const KIND_VERIFY: &str = "verify";
pub const KIND_INTEGRATE: &str = "integrate";

/// Agent role of a task kind: it picks the tier (`integrator` defaults to `small`) and the
/// prompt template.
pub fn role(kind: &str) -> Option<&'static str> {
    match kind {
        KIND_VERIFY => Some("verifier"),
        KIND_INTEGRATE => Some("integrator"),
        _ => None,
    }
}

/// What the grounding verifier decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Grounded,
    /// The agent failed or wrote no `.orch/verifier-ok`; its reasons are in `verifier-fail`.
    NotGrounded,
    /// Grounding could not run (no template): never a pass (ADR-006).
    Blocked(String),
}

/// Pass only when the agent exited 0 and left `.orch/verifier-ok`.
pub fn judge(agent_rc: i32, ok_marker: bool) -> Verdict {
    if agent_rc == 0 && ok_marker {
        Verdict::Grounded
    } else {
        Verdict::NotGrounded
    }
}

/// Failure class of a verdict. `Blocked` is `infra`: a retry cannot fix a missing file.
pub fn class(v: &Verdict) -> ExitClass {
    match v {
        Verdict::Grounded => ExitClass::Ok,
        Verdict::NotGrounded => ExitClass::Quality,
        Verdict::Blocked(_) => ExitClass::Infra,
    }
}

/// The verdict as the verify result of [`crate::run_loop::run`]: `product` gets one same-tier
/// retry, then rc 4; `blocked` returns rc 5 at once.
pub fn verify_end(v: &Verdict) -> VerifyEnd {
    match v {
        Verdict::Grounded => VerifyEnd { rc: 0, class: "ok", detail: String::new() },
        Verdict::NotGrounded => VerifyEnd { rc: 1, class: "product", detail: "grounding verifier failed".into() },
        Verdict::Blocked(why) => VerifyEnd { rc: 1, class: "blocked", detail: why.clone() },
    }
}

/// Inputs of the verifier prompt (`{{WORKTREE}}`, `{{ISSUE}}`, ...).
pub struct VerifierCtx<'a> {
    pub wt: &'a Path,
    pub template: &'a Path,
    pub issue: &'a str,
    /// Plan path, the brief for the fast lane, or `none`.
    pub plan: &'a str,
    pub default_branch: &'a str,
    pub constraints: &'a str,
}

/// One grounding pass. `agent` runs the verifier on the prompt file and returns its rc, or why
/// it did not start. Markers of a previous pass are removed first, so they cannot decide this one.
pub fn run_verifier(c: &VerifierCtx, agent: impl FnOnce(&Path) -> Result<i32, String>) -> Verdict {
    let Ok(tpl) = std::fs::read_to_string(c.template) else {
        return Verdict::Blocked(format!("verifier prompt missing ({}); grounding not checked", c.template.display()));
    };
    let orch = c.wt.join(".orch");
    let prompt = orch.join("verifier-prompt.md");
    let vars = [
        ("WORKTREE", c.wt.to_string_lossy().into_owned()),
        ("ISSUE", c.issue.to_string()),
        ("PLAN_PATH", c.plan.to_string()),
        ("DEFAULT_BRANCH", c.default_branch.to_string()),
        ("CONSTRAINTS", c.constraints.to_string()),
    ];
    let vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
    if let Err(e) = crate::orch_dir::create(&orch).and_then(|_| std::fs::write(&prompt, render_prompt(&tpl, &vars))) {
        return Verdict::Blocked(format!("cannot write the verifier prompt: {e}"));
    }
    for m in ["agent-ok", "verifier-ok", "verifier-fail"] {
        let _ = std::fs::remove_file(orch.join(m));
    }
    match agent(&prompt) {
        Ok(rc) => judge(rc, orch.join("verifier-ok").exists()),
        Err(why) => Verdict::Blocked(format!("verifier did not start: {why}")),
    }
}

/// `ORCH_GRAPH_VERIFY`: the verifier is part of the gate unless turned off (default on).
pub fn verifier_enabled(env: Option<&str>) -> bool {
    matches!(env.unwrap_or("1"), "1" | "on" | "true" | "yes")
}

/// What the integrator does for `issues` finished issue tasks.
#[derive(Debug, PartialEq, Eq)]
pub enum IntegratorPlan {
    Run,
    Skip(&'static str),
}

/// `ORCH_GRAPH_INTEGRATOR` (default `auto`: only from two issues up).
pub fn integrator_plan(env: Option<&str>, issues: usize) -> IntegratorPlan {
    match env.unwrap_or("auto") {
        "0" | "off" | "false" | "no" => IntegratorPlan::Skip("ORCH_GRAPH_INTEGRATOR off"),
        "auto" if issues < 2 => IntegratorPlan::Skip("single issue — no synthesize"),
        _ => IntegratorPlan::Run,
    }
}

/// Throwaway checkout the integrator runs in: never the maintainer's (ADR-019).
pub fn integrator_worktree_path(repo: &Path, run_id: &str) -> PathBuf {
    repo.join(".orch/worktrees").join(format!("integrator-{run_id}"))
}

/// Run the integrator on a detached worktree of HEAD, so it cannot move a branch or push the
/// default one. `agent(wt, prompt)` returns its rc; its report and ok marker are copied back to
/// `<repo>/.orch` and the worktree is removed. `Err`: blocked (no template, no worktree).
pub fn run_integrator(
    repo: &Path,
    run_id: &str,
    template: &Path,
    summaries: &str,
    agent: impl FnOnce(&Path, &Path) -> i32,
) -> Result<bool, String> {
    let tpl = std::fs::read_to_string(template)
        .map_err(|_| format!("integrator prompt missing ({}); synthesis not run", template.display()))?;
    let orch = repo.join(".orch");
    // A report left by an earlier run must not be taken for this run's result.
    let _ = std::fs::remove_file(orch.join("integrator-report.md"));
    let wt = integrator_worktree_path(repo, run_id);
    let wt_s = wt.to_string_lossy().into_owned();
    let body = render_prompt(&tpl, &[("REPO_ROOT", &wt_s), ("WORKER_SUMMARIES", "see below")]);
    let prompt = orch.join("integrator-prompt.md");
    crate::orch_dir::create(&orch)
        .and_then(|_| std::fs::write(&prompt, format!("{body}\n\n## Worker payloads\n{summaries}\n")))
        .map_err(|e| e.to_string())?;

    let _ = git(repo, &["worktree", "remove", "--force", &wt_s]);
    crate::orch_dir::create(wt.parent().unwrap_or(repo)).map_err(|e| e.to_string())?;
    git(repo, &["worktree", "add", "-q", "--detach", &wt_s, "HEAD"])?;
    let rc = agent(&wt, &prompt);
    for f in ["integrator-report.md", "integrator-ok"] {
        let _ = std::fs::copy(wt.join(".orch").join(f), orch.join(f));
    }
    let _ = git(repo, &["worktree", "remove", "--force", &wt_s]);
    Ok(rc == 0)
}

fn kind_task(kind: &str, title: String, parent: Option<&str>, run: Option<&str>, repo: Option<&str>) -> io::Result<String> {
    let mut extra = Map::new();
    extra.insert("kind".into(), json!(kind));
    task::create(NewTask {
        title,
        run: run.map(str::to_string),
        repo: repo.map(str::to_string),
        parent: parent.map(str::to_string),
        extra,
        ..NewTask::default()
    })
}

/// `kind=verify` child of an issue task: one grounding check of its worktree.
pub fn create_verify_task(parent: &str, run: Option<&str>, repo: Option<&str>) -> io::Result<String> {
    kind_task(KIND_VERIFY, "grounding verifier".into(), Some(parent), run, repo)
}

/// `kind=integrate` task over `children` (issue tasks): it waits for them (`depends`) and
/// aggregates them (`aggregates`, which does not gate). Its tier is the `integrator` default.
pub fn create_integrate_task(children: &[String], run: Option<&str>, repo: Option<&str>) -> io::Result<String> {
    let id = kind_task(KIND_INTEGRATE, "integrator".into(), None, run, repo)?;
    for c in children {
        task::edge(&id, c, "depends", run)?;
        task::edge(&id, c, "aggregates", run)?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::paths::TempHome;
    use crate::run_loop::{self, AgentEnd};
    use crate::task::Tasks;
    use std::cell::Cell;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cdamux-grounding-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn init_repo(dir: &Path) {
        for args in [&["init", "-q", "-b", "main"][..], &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "init"]] {
            assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success());
        }
    }

    fn ctx<'a>(wt: &'a Path, template: &'a Path) -> VerifierCtx<'a> {
        VerifierCtx { wt, template, issue: "751", plan: "none", default_branch: "main", constraints: "ADR-006" }
    }

    #[test]
    fn verdict_table_class_and_loop_rc() {
        // verdict -> (class, rc of the run loop when every pass gives that verdict).
        let rows = [
            (Verdict::Grounded, ExitClass::Ok, 0),
            (Verdict::NotGrounded, ExitClass::Quality, 4),
            (Verdict::Blocked("no template".into()), ExitClass::Infra, 5),
        ];
        for (v, want_class, want_rc) in rows {
            assert_eq!(class(&v), want_class, "{v:?}");
            let out = run_loop::run(10, |_| AgentEnd { rc: 0, agent_ok: false, silent: None, refused: None }, || verify_end(&v), |_, _| {});
            assert_eq!(out.rc, want_rc, "{v:?}: {}", out.reason);
        }
        assert_eq!(judge(0, true), Verdict::Grounded);
        assert_eq!(judge(0, false), Verdict::NotGrounded);
        assert_eq!(judge(1, true), Verdict::NotGrounded);
    }

    #[test]
    fn added_todo_is_quoted_retried_once_at_the_same_tier_then_stops_rc_4() {
        let wt = tmp("todo");
        let tpl = wt.join("verifier.md");
        std::fs::write(&tpl, "Verify {{WORKTREE}} for #{{ISSUE}} vs {{DEFAULT_BRANCH}}").unwrap();
        // Built at runtime so the grounding grep does not trip on this fixture.
        let marker = ["TO", "DO"].concat();
        let diff = format!("+++ b/src/a.rs\n+    // {marker} fix later\n");
        let passes = Cell::new(0);
        let out = run_loop::run(
            10,
            |_| AgentEnd { rc: 0, agent_ok: false, silent: None, refused: None },
            || {
                let v = run_verifier(&ctx(&wt, &tpl), |prompt| {
                    passes.set(passes.get() + 1);
                    assert!(std::fs::read_to_string(prompt).unwrap().contains("#751 vs main"));
                    // Stub verifier: fail on an added marker and quote the hunk.
                    let hunk = diff.lines().find(|l| l.starts_with('+') && l.contains(marker.as_str())).unwrap();
                    std::fs::write(wt.join(".orch/verifier-fail"), format!("- added marker:\n{hunk}\n")).unwrap();
                    Ok(0)
                });
                assert_eq!(v, Verdict::NotGrounded);
                verify_end(&v)
            },
            |_, _| {},
        );
        assert_eq!(out.rc, 4);
        assert!(out.reason.starts_with("quality:"), "{}", out.reason);
        assert_eq!(passes.get(), 2, "one retry, no third pass");
        // The retry prompt of the loop carries the quoted hunk.
        let retry = crate::verify::write_retry_prompt(&wt.join(".orch/verifier-prompt.md"), &wt, &wt.join("none.log"), true).unwrap();
        assert!(std::fs::read_to_string(retry).unwrap().contains(&format!("+    // {marker} fix later")));
        let _ = std::fs::remove_dir_all(&wt);
    }

    #[test]
    fn stale_markers_do_not_decide_and_ok_marker_passes() {
        let wt = tmp("marker");
        let tpl = wt.join("verifier.md");
        std::fs::write(&tpl, "x").unwrap();
        std::fs::create_dir_all(wt.join(".orch")).unwrap();
        std::fs::write(wt.join(".orch/verifier-ok"), "old").unwrap();
        assert_eq!(run_verifier(&ctx(&wt, &tpl), |_| Ok(0)), Verdict::NotGrounded);
        let refused = run_verifier(&ctx(&wt, &tpl), |_| Err("trust: no".into()));
        assert_eq!(refused, Verdict::Blocked("verifier did not start: trust: no".into()));
        let v = run_verifier(&ctx(&wt, &tpl), |_| {
            std::fs::write(wt.join(".orch/verifier-ok"), "grounded").unwrap();
            Ok(0)
        });
        assert_eq!(v, Verdict::Grounded);
        let _ = std::fs::remove_dir_all(&wt);
    }

    /// The mechanical greps of `verifier.md`, run as the verifier runs them, on a real diff.
    #[test]
    fn the_skip_rule_flags_test_skips_not_iterator_skips() {
        let prompt = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/verifier.md"));
        let greps: Vec<&str> = prompt.split('`').filter(|s| s.starts_with("git diff ") && s.contains("| grep ")).collect();
        let d = tmp("skip-rule");
        init_repo(&d);
        git(&d, &["update-ref", "refs/remotes/origin/main", "HEAD"]).unwrap();
        // `@` stands for the skip call: built at runtime so the grounding grep does not trip.
        let call = [".sk", "ip("].concat();
        let skips = [
            "test@'a')", "  it@'b')", "describe@'c')", "QUnit@'d')", "specify@'e')", "bench@'f')",
            "authTest@'g')", "  @'h')", "it.each([1, 2])@'i')", "this@)",
        ];
        let rust = ["std::env::args()@1);", "rows.iter().enumerate()@offset);", "        @1)", "it@n);"];
        let marker = ["// TO", "DO later"].concat();
        let write = |name: &str, lines: &[&str]| {
            std::fs::write(d.join(name), lines.join("\n").replace('@', &call) + "\n").unwrap();
        };
        write("a.test.ts", &skips);
        write("a.rs", &[&rust[..], &[marker.as_str()]].concat());
        git(&d, &["add", "."]).unwrap();
        git(&d, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "work"]).unwrap();
        let mut flagged = String::new();
        for line in &greps {
            let line = line.replace("{{DEFAULT_BRANCH}}", "main");
            let out = Command::new("bash").args(["-c", &line]).current_dir(&d).output().unwrap();
            flagged += &String::from_utf8_lossy(&out.stdout);
        }
        let has = |line: &str| flagged.lines().any(|f| f.split_once(":+").is_some_and(|(_, text)| text == line.replace('@', &call)));
        for line in skips {
            assert!(has(line), "missed {line}: {flagged}");
        }
        for line in rust {
            assert!(!has(line), "flagged {line}: {flagged}");
        }
        assert!(has(&marker), "Rust files keep the other rules: {flagged}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `dontAsk` denies `touch` and redirects, and a denied write stops the agent: each role
    /// prompt that asks for a marker names the Write tool.
    #[test]
    fn marker_prompts_name_the_write_tool() {
        for (name, prompt) in [
            ("verifier.md", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/verifier.md"))),
            ("integrator.md", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/integrator.md"))),
        ] {
            assert!(prompt.contains("with the Write tool"), "{name}");
            assert!(!prompt.contains("touch `"), "{name}");
        }
    }

    #[test]
    fn missing_templates_block_fail_closed() {
        let d = tmp("missing");
        init_repo(&d);
        let none = d.join("nope.md");
        let ran = Cell::new(false);
        let v = run_verifier(&ctx(&d, &none), |_| {
            ran.set(true);
            Ok(0)
        });
        assert!(matches!(&v, Verdict::Blocked(m) if m.contains("verifier prompt missing")), "{v:?}");
        let err = run_integrator(&d, "r1", &none, "", |_, _| {
            ran.set(true);
            0
        })
        .unwrap_err();
        assert!(err.contains("integrator prompt missing"), "{err}");
        assert!(!ran.get(), "no agent without a template");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn waiver_env_table() {
        for (env, on) in [(None, true), (Some("1"), true), (Some("on"), true), (Some("0"), false), (Some("off"), false)] {
            assert_eq!(verifier_enabled(env), on, "{env:?}");
        }
        assert_eq!(integrator_plan(None, 1), IntegratorPlan::Skip("single issue — no synthesize"));
        assert_eq!(integrator_plan(Some("auto"), 2), IntegratorPlan::Run);
        assert_eq!(integrator_plan(Some("off"), 5), IntegratorPlan::Skip("ORCH_GRAPH_INTEGRATOR off"));
        assert_eq!(integrator_plan(Some("1"), 1), IntegratorPlan::Run);
    }

    #[test]
    fn integrator_runs_in_a_throwaway_worktree_and_copies_the_report_back() {
        let d = tmp("integrator");
        init_repo(&d);
        let tpl = d.join("integrator.md");
        std::fs::write(&tpl, "Repo: {{REPO_ROOT}}\n{{WORKER_SUMMARIES}}").unwrap();
        let head = git(&d, &["rev-parse", "HEAD"]).unwrap();
        let wt = integrator_worktree_path(&d, "it1");
        let seen = std::cell::RefCell::new(None);
        let ok = run_integrator(&d, "it1", &tpl, "--- worker #1 ---", |cwd, prompt| {
            *seen.borrow_mut() = Some((cwd.to_path_buf(), std::fs::read_to_string(prompt).unwrap()));
            std::fs::create_dir_all(cwd.join(".orch")).unwrap();
            std::fs::write(cwd.join(".orch/integrator-report.md"), "synthesis").unwrap();
            std::fs::write(cwd.join(".orch/integrator-ok"), "").unwrap();
            0
        })
        .unwrap();
        assert!(ok);
        let (cwd, prompt) = seen.into_inner().unwrap();
        assert_eq!(cwd, wt, "ran in its own worktree");
        assert!(prompt.contains(&format!("Repo: {}", wt.display())) && prompt.contains("--- worker #1 ---"));
        assert_eq!(std::fs::read_to_string(d.join(".orch/integrator-report.md")).unwrap(), "synthesis");
        assert!(d.join(".orch/integrator-ok").exists());
        assert!(!wt.exists(), "throwaway worktree removed");
        assert_eq!(git(&d, &["worktree", "list"]).unwrap().lines().count(), 1, "no worktree left registered");
        assert_eq!(git(&d, &["rev-parse", "HEAD"]).unwrap(), head, "default branch untouched");
        assert_eq!(git(&d, &["status", "--porcelain", "--untracked-files=no"]).unwrap(), "");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_integrator_is_reported_and_leaves_no_stale_report() {
        let d = tmp("integrator-fail");
        init_repo(&d);
        let tpl = d.join("integrator.md");
        std::fs::write(&tpl, "x").unwrap();
        std::fs::create_dir_all(d.join(".orch")).unwrap();
        std::fs::write(d.join(".orch/integrator-report.md"), "old").unwrap();
        assert!(!run_integrator(&d, "it2", &tpl, "", |_, _| 3).unwrap());
        assert!(!d.join(".orch/integrator-report.md").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_issue_tasks_and_an_integrator_form_the_graph() {
        TempHome::with(|_| {
            let mk = |n| task::create(NewTask { title: format!("issue {n}"), github_issue: Some(n), ..NewTask::default() }).unwrap();
            let (a, b) = (mk(1), mk(2));
            let v = create_verify_task(&a, Some("r-1"), None).unwrap();
            let i = create_integrate_task(&[a.clone(), b.clone()], Some("r-1"), None).unwrap();
            let t = Tasks::load();
            assert_eq!(t.tasks[&v].kind.as_deref(), Some("verify"));
            assert_eq!(t.tasks[&v].parent.as_deref(), Some(a.as_str()));
            assert_eq!(t.tasks[&i].kind.as_deref(), Some("integrate"));
            let aggregates = t.edges.iter().filter(|e| e.kind == "aggregates" && e.from == i).count();
            assert_eq!(aggregates, 2);
            assert_eq!(t.blockers(&i).len(), 2, "waits for both issue tasks");
            assert_eq!(role("integrate"), Some("integrator"));
            // An orchestrated verify runs with the parent's tier set.
            for v in ["ORCH_TIER", "ORCH_TIER_INTEGRATOR"] {
                std::env::remove_var(v);
            }
            assert_eq!(crate::tiers::resolve_tier(role("integrate").unwrap(), None, None), "small");
        });
    }
}

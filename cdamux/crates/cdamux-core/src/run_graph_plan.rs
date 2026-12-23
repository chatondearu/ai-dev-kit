//! `cdamux run --issue N --graph-plan FILE` (PLAN-906, ADR-033 decision 8): port of
//! `orch_graph_plan_run`. The plan's tasks become `task plan` tasks and `depends` edges
//! (ADR-029); the agent then runs each one in the issue worktree in dependency order, a task
//! may only touch its `paths`, and `.orch/graph-plan-complete` tells the issue run to ship only.
//! Tasks run one at a time (the bash `auto` mode also runs disjoint ones in parallel; same
//! result, see `cdamux/docs/run.md`), and the integrator agent is not run.

use crate::run_issue::{Host, Step};
use crate::task;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

const TIERS: [&str; 4] = ["small", "medium", "large", "xxl"];
/// Written in the worktree once every task is done.
pub const COMPLETE_MARKER: &str = ".orch/graph-plan-complete";

#[derive(Debug, PartialEq, Eq)]
pub struct PlanTask {
    pub id: String,
    pub prompt: String,
    pub paths: Vec<String>,
    pub deps: Vec<String>,
    pub tier: Option<String>,
}

/// Validate a plan for `issue` and return its tasks in dependency order (file order among
/// the ready ones). Same refusals as `orch_graph_plan_run`, plus the `task plan` ones.
pub fn parse(text: &str, issue: &str) -> Result<Vec<PlanTask>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("graph-plan: plan is not JSON: {e}"))?;
    if let Some(pi) = v.get("issue").filter(|i| !i.is_null()).map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_string)) {
        if pi != issue {
            return Err(format!("graph-plan: plan issue {pi} != --issue {issue}"));
        }
    }
    let raw = v["tasks"].as_array().filter(|t| !t.is_empty()).ok_or("graph-plan: tasks array empty")?;
    let strs = |x: &Value| x.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let mut tasks = Vec::new();
    for t in raw {
        let id = t["id"].as_str().ok_or("graph-plan: a task has no `id`")?.to_string();
        let tier = t["tier"].as_str().map(str::to_string);
        if t.get("tier").is_some_and(|x| !x.is_null()) && !tier.as_deref().is_some_and(|t| TIERS.contains(&t)) {
            return Err(format!("graph-plan: tier must be small, medium, large or xxl (task {id}: {})", t["tier"]));
        }
        tasks.push(PlanTask { prompt: t["prompt"].as_str().unwrap_or_default().to_string(), paths: strs(&t["paths"]), deps: strs(&t["deps"]), id, tier });
    }
    let mut order: Vec<PlanTask> = Vec::new();
    let mut done: HashSet<String> = HashSet::new();
    while !tasks.is_empty() {
        let at = tasks.iter().position(|t| t.deps.iter().all(|d| done.contains(d))).ok_or("graph-plan: dependency cycle or unknown dependency")?;
        let t = tasks.remove(at);
        done.insert(t.id.clone());
        order.push(t);
    }
    Ok(order)
}

/// `file` is inside one of `paths` (a path or directory prefix, `*` suffix allowed).
fn allowed(file: &str, paths: &[String]) -> bool {
    paths.iter().any(|p| {
        let p = p.trim_end_matches('/');
        match p.strip_suffix('*') {
            Some(stem) => file.starts_with(stem),
            None => file == p || file.starts_with(&format!("{p}/")),
        }
    })
}

/// Files changed in `wt` since `base` (commits, edits, untracked), minus `.orch/`.
fn changed(wt: &Path, base: &str) -> HashSet<String> {
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(wt).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut out: HashSet<String> = git(&["diff", "--name-only", base, "HEAD"]).lines().map(str::to_string).collect();
    for l in git(&["status", "--porcelain", "-uall"]).lines() {
        let f = l.get(3..).unwrap_or_default();
        out.insert(f.rsplit(" -> ").next().unwrap_or(f).to_string());
    }
    out.retain(|f| !f.is_empty() && !f.starts_with(".orch/"));
    out
}

fn head(wt: &Path) -> String {
    Command::new("git").arg("-C").arg(wt).args(["rev-parse", "HEAD"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// Run the plan to its end; `Err` is the reason the issue is blocked. The issue run follows.
pub fn run(host: &dyn Host, text: &str, issue: &str, run: &str, repo: &Path, max_iter: u32) -> Result<(), String> {
    let tasks = parse(text, issue)?;
    task::plan(text, Some(run), Some(&repo.display().to_string())).map_err(|e| format!("graph-plan: {e}"))?;
    let prep = host.prepare().map_err(|e| format!("graph-plan: cannot prepare issue {issue}: {e}"))?;
    let wt = &prep.wt;
    // A marker left by an earlier run must not tell this one its tasks already ran.
    let _ = std::fs::remove_file(wt.join(COMPLETE_MARKER));
    let never = || false;
    for (i, t) in tasks.iter().enumerate() {
        let file = wt.join(format!(".orch/task-{}-prompt.md", t.id));
        let body = format!(
            "# Graph plan task {id} (issue #{issue})\n\nWorktree: {wt}\nOnly modify files under: {paths}\n\n{prompt}\n\nWrite `.orch/task-{id}-result.json` when done.\n",
            id = t.id,
            wt = wt.display(),
            paths = t.paths.join(", "),
            prompt = t.prompt
        );
        std::fs::write(&file, body).map_err(|e| format!("graph-plan: cannot write {}: {e}", file.display()))?;
        let base = head(wt);
        let baseline = changed(wt, &base);
        let tier_before = std::env::var("ORCH_TIER").ok();
        if let Some(tier) = &t.tier {
            std::env::set_var("ORCH_TIER", tier);
            host.wrote_at(tier);
        }
        let end = host.agent(&Step { wt, prompt: &file, iter: u32::try_from(i + 1).unwrap_or(u32::MAX), max: max_iter, phase: "implement", retry: false, interrupt: &never });
        match tier_before {
            Some(v) => std::env::set_var("ORCH_TIER", v),
            None if t.tier.is_some() => std::env::remove_var("ORCH_TIER"),
            None => {}
        }
        if let Some(why) = end.silent {
            return Err(format!("graph-plan: task {}: {why}", t.id));
        }
        if let Some(why) = end.refused {
            return Err(format!("graph-plan: task {} failed: {}", t.id, crate::run_loop::refused_reason(&why)));
        }
        if end.rc != 0 {
            return Err(format!("graph-plan: task {} failed (agent rc {})", t.id, end.rc));
        }
        if !t.paths.is_empty() {
            let mut bad: Vec<String> = changed(wt, &base).into_iter().filter(|f| !baseline.contains(f) && !allowed(f, &t.paths)).collect();
            bad.sort();
            if !bad.is_empty() {
                return Err(format!("graph-plan: task {} blocked, files outside paths: {}", t.id, bad.join(",")));
            }
        }
    }
    std::fs::write(wt.join(COMPLETE_MARKER), "").map_err(|e| format!("graph-plan: cannot write marker: {e}"))?;
    Ok(())
}

/// Runs the plan inside [`Host::prepare`], so a plan failure is a blocked run: `run.start`,
/// `run.end`, the `error` notice and the heartbeat of `run_issue::execute` all cover it.
pub struct PlanHost<'a> {
    pub inner: &'a dyn Host,
    pub text: String,
    pub issue: String,
    pub run: String,
    pub repo: std::path::PathBuf,
    pub max_iter: u32,
}

impl Host for PlanHost<'_> {
    fn prepare(&self) -> Result<crate::run_issue::Prepared, String> {
        run(self.inner, &self.text, &self.issue, &self.run, &self.repo, self.max_iter)?;
        self.inner.prepare()
    }
    fn pr(&self, branch: &str) -> Result<Option<crate::run_issue::Pr>, String> {
        self.inner.pr(branch)
    }
    fn agent(&self, step: &Step) -> crate::run_loop::AgentEnd {
        self.inner.agent(step)
    }
    fn agent_exit(&self, wt: &Path, rc: i32, class: crate::run_loop::ExitClass) {
        self.inner.agent_exit(wt, rc, class)
    }
    fn verify(&self, wt: &Path) -> crate::run_loop::VerifyEnd {
        self.inner.verify(wt)
    }
    fn ship(&self) -> Option<&dyn crate::run_ship::Ship> {
        self.inner.ship()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hermetic::Command;
    use crate::paths::TempHome;
    use crate::run_issue::Prepared;
    use crate::run_loop::{AgentEnd, ExitClass, VerifyEnd};
    use std::cell::RefCell;
    use std::path::PathBuf;

    /// Agent stub: writes `file` in the worktree on every hop and records `ORCH_TIER`.
    struct Stub {
        dir: tempfile::TempDir,
        file: &'static str,
        rc: i32,
        tiers: RefCell<Vec<Option<String>>>,
        wrote: RefCell<Vec<String>>,
    }

    impl Stub {
        fn new(file: &'static str, rc: i32) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let git = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(dir.path()).args(a).output().unwrap().status.success());
            git(&["init", "-q"]);
            git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
            Self { dir, file, rc, tiers: RefCell::default(), wrote: RefCell::default() }
        }
    }

    impl Host for Stub {
        fn prepare(&self) -> Result<Prepared, String> {
            std::fs::create_dir_all(self.dir.path().join(".orch")).unwrap();
            Ok(Prepared { wt: self.dir.path().to_path_buf(), prompt: PathBuf::new(), title: "t".into() })
        }
        fn pr(&self, _: &str) -> Result<Option<crate::run_issue::Pr>, String> {
            Ok(None)
        }
        fn agent(&self, s: &Step) -> AgentEnd {
            self.tiers.borrow_mut().push(std::env::var("ORCH_TIER").ok());
            let f = s.wt.join(self.file);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
            AgentEnd { rc: self.rc, agent_ok: false, silent: None, refused: None }
        }
        fn wrote_at(&self, tier: &str) {
            self.wrote.borrow_mut().push(tier.to_string());
        }
        fn agent_exit(&self, _: &Path, _: i32, _: ExitClass) {}
        fn verify(&self, _: &Path) -> VerifyEnd {
            VerifyEnd { rc: 0, class: "ok", detail: String::new() }
        }
    }

    const ONE: &str = r#"{"tasks": [{"id": "a", "prompt": "p", "paths": ["docs/"], "tier": "small"}]}"#;
    /// No tier: tests that run in parallel with the tier one must not touch `ORCH_TIER`.
    const UNTIERED: &str = r#"{"tasks": [{"id": "a", "prompt": "p", "paths": ["docs/"]}]}"#;

    #[test]
    fn a_task_writing_outside_its_paths_blocks_the_run() {
        let _home = TempHome::new();
        let host = Stub::new("src/x.rs", 0);
        let err = run(&host, UNTIERED, "1", "r-gp1", Path::new("/repo"), 3).unwrap_err();
        assert!(err.contains("task a blocked, files outside paths: src/x.rs"), "{err}");
        assert!(!host.dir.path().join(COMPLETE_MARKER).exists());
    }

    #[test]
    fn a_failing_agent_blocks_the_run() {
        let _home = TempHome::new();
        let host = Stub::new("docs/x.md", 3);
        assert!(run(&host, UNTIERED, "1", "r-gp2", Path::new("/repo"), 3).unwrap_err().contains("agent rc 3"));
    }

    #[test]
    fn a_done_plan_writes_the_marker_and_restores_the_tier() {
        let _home = TempHome::new();
        let host = Stub::new("docs/x.md", 0);
        std::fs::create_dir_all(host.dir.path().join(".orch")).unwrap();
        run(&host, ONE, "1", "r-gp3", Path::new("/repo"), 3).unwrap();
        assert!(host.dir.path().join(COMPLETE_MARKER).exists());
        assert_eq!(*host.tiers.borrow(), [Some("small".to_string())]);
        assert_eq!(*host.wrote.borrow(), ["small"]);
    }

    const PLAN: &str = r#"{"issue": 7, "tasks": [
        {"id": "b", "prompt": "second", "paths": ["src/"], "deps": ["a"]},
        {"id": "a", "prompt": "first", "paths": ["docs/"], "tier": "small"}]}"#;

    #[test]
    fn dependencies_set_the_order() {
        let t = parse(PLAN, "7").unwrap();
        assert_eq!(t.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(t[0].tier.as_deref(), Some("small"));
    }

    #[test]
    fn refuses_a_wrong_issue_a_bad_tier_and_a_cycle() {
        assert!(parse(PLAN, "8").unwrap_err().contains("plan issue 7 != --issue 8"));
        assert!(parse(r#"{"tasks": [{"id": "a", "tier": "huge"}]}"#, "1").unwrap_err().contains("tier must be"));
        assert!(parse(r#"{"tasks": [{"id": "a", "deps": ["b"]}, {"id": "b", "deps": ["a"]}]}"#, "1").is_err());
        assert!(parse(r#"{"tasks": []}"#, "1").unwrap_err().contains("tasks array empty"));
    }

    #[test]
    fn paths_match_a_directory_prefix_not_a_sibling() {
        let p = vec!["src/".to_string(), "README.md".to_string()];
        assert!(allowed("src/a/b.rs", &p) && allowed("README.md", &p));
        assert!(!allowed("src2/a.rs", &p) && !allowed("docs/x", &p));
        assert!(allowed("src/x", &["src/*".to_string()]));
    }
}

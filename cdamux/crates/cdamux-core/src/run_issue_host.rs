//! The real [`Host`] of `cdamux run --issue N` (slice 5b of #679): `git worktree` and
//! [`crate::run_prep`] for the checkout and the prompt, [`crate::launch`] for the agent (the
//! client of the role, tier, boundary, `agent.spawn` event), [`crate::verify`] for the slice
//! verify, `gh` for the PR lookup. Push and PR creation are the agent's, through the worker
//! helpers `cdamux worker push` / `pr-create` (ADR-028): the host never pushes.

use crate::boundary::Guard;
use crate::heavy;
use crate::launch::{self, LaunchReq, Mode, Probe, Resolved};
use crate::run_issue::{Host, Pr, Prepared, Step};
use crate::run_loop::{self, AgentEnd, ExitClass, VerifyEnd};
use crate::run_pr_fix_host::template_candidates;
use crate::run_prep::{self, git, render_prompt};
use crate::task_pick::{self, Lane};
use crate::verify::{self, Level, VerifyEnv};
use crate::watchdog::{self, Phase, Watch, Watched};
use std::cell::RefCell;
use crate::AgentsConfig;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `(default branch, base ref)` of `repo`: the base is `origin/<default>` once fetched (Q11,
/// H6), else the local default branch. The fetch is best-effort: a repo without a remote runs.
pub fn base_ref(repo: &Path) -> (String, String) {
    let default = git(repo, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .ok()
        .and_then(|r| r.strip_prefix("origin/").map(str::to_string))
        .or_else(|| ["main", "master"].into_iter().find(|b| git(repo, &["rev-parse", "--verify", "-q", b]).is_ok()).map(str::to_string))
        .or_else(|| git(repo, &["branch", "--show-current"]).ok().filter(|b| !b.is_empty()))
        .unwrap_or_else(|| "main".into());
    let _ = git(repo, &["fetch", "-q", "origin", &default]);
    let remote = format!("origin/{default}");
    let base = if git(repo, &["rev-parse", "--verify", "-q", &remote]).is_ok() { remote } else { default.clone() };
    (default, base)
}

/// The worker client: `--agent`, `ORCH_AGENT_WORKER`, `ORCH_AGENT`, the parent session's,
/// else `PATH`.
pub fn worker_client(agents: &AgentsConfig, flag: Option<&str>) -> Result<Resolved, String> {
    launch::resolve_client("worker", flag, agents, &Probe::real())
}

pub fn branch_of(issue: &str) -> String {
    format!("feat/{issue}-{}", slug_of(issue))
}

pub fn slug_of(issue: &str) -> String {
    format!("issue-{issue}")
}

pub struct RunHost {
    repo: PathBuf,
    issue: String,
    branch: String,
    base: String,
    default: String,
    run: String,
    client: Resolved,
    agents: AgentsConfig,
    /// `HEAD` of the worktree when the run began: a MERGED PR still at that sha is an earlier run's.
    start_head: RefCell<Option<String>>,
}

impl RunHost {
    pub fn new(repo: PathBuf, issue: &str, run: &str, base: (String, String), client: Resolved, agents: AgentsConfig) -> Self {
        Self {
            repo,
            issue: issue.into(),
            branch: branch_of(issue),
            default: base.0,
            base: base.1,
            run: run.into(),
            client,
            agents,
            start_head: RefCell::new(None),
        }
    }

    fn worktree_head(&self) -> Option<String> {
        let wt = run_prep::worktree_path(&self.repo, &self.issue, &slug_of(&self.issue));
        git(&wt, &["rev-parse", "HEAD"]).ok().filter(|h| !h.is_empty())
    }

    fn numeric(&self) -> bool {
        !self.issue.is_empty() && self.issue.chars().all(|c| c.is_ascii_digit())
    }

    /// Title and body of the GitHub issue; a foam-only slug has none (ADR-016).
    fn issue_text(&self) -> (String, String) {
        let none = || ("N/A".to_string(), String::new());
        if !self.numeric() {
            return none();
        }
        let out = Command::new("gh")
            .current_dir(&self.repo)
            .args(["issue", "view", &self.issue, "--json", "title,body"])
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let Some(v) = out.ok().filter(|o| o.status.success()).and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok()) else {
            return none();
        };
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        (Some(text("title")).filter(|t| !t.is_empty()).unwrap_or_else(|| "N/A".into()), text("body"))
    }
}

/// The OPEN PR of a `gh pr list` answer, else a MERGED one whose head is `head`. `head` is
/// `None` until the run made a commit, so a stale merged PR of an earlier run never matches.
fn pick_pr(list: &serde_json::Value, head: Option<&str>) -> Option<Pr> {
    let prs = || list.as_array().into_iter().flatten();
    let pr = |p: &serde_json::Value, state: &str| Some(Pr { number: p["number"].as_u64()?, state: state.to_string() });
    prs().find(|p| p["state"] == "OPEN").and_then(|p| pr(p, "OPEN")).or_else(|| {
        let head = head?;
        prs().find(|p| p["state"] == "MERGED" && p["headRefOid"] == head).and_then(|p| pr(p, "MERGED"))
    })
}

fn guard() -> Result<Guard, String> {
    std::env::var("ORCH_GUARD").ok().filter(|g| !g.is_empty()).map_or(Ok(Guard::default()), |g| Guard::parse(&g))
}

impl Host for RunHost {
    fn prepare(&self) -> Result<Prepared, String> {
        let slug = slug_of(&self.issue);
        let wt = run_prep::worktree_path(&self.repo, &self.issue, &slug);
        if !wt.exists() {
            let min: u64 = std::env::var("ORCH_MIN_FREE_GIB").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
            let orch = self.repo.join(".orch");
            run_prep::disk_check(run_prep::free_kib(&orch), min, run_prep::checkout_kib(&self.repo), &orch)?;
        }
        run_prep::worktree_add(&self.repo, &self.issue, &slug, &self.branch, &self.base)?;
        run_prep::worktree_bootstrap(&self.repo, &wt, std::env::var("ORCH_COPY_ENV").as_deref() == Ok("1"));
        *self.start_head.borrow_mut() = self.worktree_head();

        let (mut title, body) = self.issue_text();
        let ctx = run_prep::resolve_context(&self.repo, &self.issue, &body);
        let comments = self.numeric().then(|| task_pick::gh_comments(&self.repo, &self.issue));
        let spec = task_pick::pick(&self.repo, Some(&wt), &self.issue, &self.base, comments)
            .map_err(|missing| format!("no spec: {}", missing.join("; ")))?;
        task_pick::write_spec(&wt, &spec).map_err(|e| e.to_string())?;
        if title == "N/A" {
            title = spec.title.clone().unwrap_or(title);
        }
        let (plan, brief) = match spec.lane {
            Lane::Full => (spec.spec_ref.as_str(), "N/A"),
            Lane::Fast => ("N/A", task_pick::BRIEF_REF),
        };
        let tried = template_candidates(&self.repo, "ORCH_WORKER_PROMPT", "worker.md");
        let template = tried.iter().find_map(|p| std::fs::read_to_string(p).ok()).ok_or_else(|| {
            format!("no worker prompt (tried {}; ORCH_WORKER_PROMPT overrides)", tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))
        })?;
        let board = self.repo.join("skills/core/cda-kanban/scripts/foam-board.sh");
        let board = if board.is_file() { board.display().to_string() } else { "foam-board.sh".into() };
        let prompt = render_prompt(
            &template,
            &[
                ("BOARD", &board),
                ("ISSUE", &self.issue),
                ("BRANCH", &self.branch),
                ("WORKTREE", &wt.display().to_string()),
                ("REPO_ROOT", &self.repo.display().to_string()),
                ("TITLE", &title),
                ("PLAN_PATH", plan),
                ("BRIEF_PATH", brief),
                ("LANE", spec.lane.as_str()),
                ("PRD_PATH", &ctx.prd_path),
                ("EPIC", &ctx.epic),
                ("CONSTRAINTS", &ctx.constraints),
                ("DEFAULT_BRANCH", &self.default),
            ],
        );
        let path = wt.join(".orch/worker-prompt.md");
        std::fs::create_dir_all(wt.join(".orch")).and_then(|()| std::fs::write(&path, prompt)).map_err(|e| e.to_string())?;
        Ok(Prepared { wt, prompt: path, title })
    }

    fn pr(&self, branch: &str) -> Result<Option<Pr>, String> {
        let out = Command::new("gh")
            .current_dir(&self.repo)
            .args(["pr", "list", "--head", branch, "--state", "all", "--json", "number,state,headRefOid"])
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run gh: {e}"))?;
        if !out.status.success() {
            return Err("gh pr list failed".into());
        }
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("gh answered no JSON: {e}"))?;
        let head = self.worktree_head();
        let fresh = head.is_some() && head != *self.start_head.borrow();
        Ok(pick_pr(&v, head.as_deref().filter(|_| fresh)))
    }

    fn agent(&self, step: &Step) -> AgentEnd {
        let _ = std::fs::remove_file(step.wt.join(".orch/agent-ok"));
        // Hops after the first get the tail of the failed verify (`orch_verify_retry_prompt`).
        let prompt = if step.phase == "fix" {
            verify::write_retry_prompt(step.prompt, step.wt, &step.wt.join(".orch/verify.log"), false).unwrap_or_else(|_| step.prompt.to_path_buf())
        } else {
            step.prompt.to_path_buf()
        };
        let host = format!("w-{}", slug_of(&self.issue)).replace(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'), "_");
        let guard = match guard() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("run: {e}");
                return AgentEnd { rc: 127, agent_ok: false, silent: None };
            }
        };
        let req = LaunchReq {
            role: "worker",
            client: &self.client,
            tier: None,
            role_tier: None,
            agents: &self.agents,
            prompt_file: &prompt,
            cwd: step.wt,
            repo: Some(&self.repo),
            host: &host,
            run: Some(&self.run),
            agent_id: None,
            guard,
            unguarded: std::env::var("ORCH_UNGUARDED").as_deref() == Ok("1"),
            web: false,
            mode: Mode::Print,
            log: None,
            keep: false,
        };
        // The agent writes its log itself: log growth is one of the silence signals. A hop that is
        // not implement (the open-PR step) uses the fix bound.
        let log = step.wt.join(format!(".orch/agent-{}-{}.log", step.phase, step.iter));
        let _ = std::fs::remove_file(&log);
        let phase = if step.phase == "implement" { Phase::Implement } else { Phase::Fix };
        let bound_ms = watchdog::silent_ms(phase);
        let events = crate::log::log_dir().ok();
        let watch = bound_ms.map(|bound_ms| Watch {
            bound_ms,
            worktree: step.wt,
            log: &log,
            events: events.as_deref(),
            run: Some(&self.run),
            agent: None,
            pane: &|| 0,
            paused: &heavy::clock_paused,
            interrupt: step.interrupt,
        });
        let (rc, watched) = match launch::launch_watched(&req, watch.as_ref()) {
            Ok(h) => (h.rc, h.watched),
            Err(e) => {
                eprintln!("{e}");
                (127, None)
            }
        };
        let silent = (watched == Some(Watched::Silent))
            .then(|| format!("silent {} {}/{} ({}s)", step.phase, step.iter, step.max, bound_ms.unwrap_or(0) as f64 / 1000.0));
        AgentEnd { rc, agent_ok: step.wt.join(".orch/agent-ok").exists(), silent }
    }

    fn agent_exit(&self, wt: &Path, rc: i32, class: ExitClass) {
        run_loop::emit_agent_exit(wt, rc, class);
    }

    fn verify(&self, wt: &Path) -> VerifyEnd {
        let env = VerifyEnv::from_env();
        let log = wt.join(".orch/verify.log");
        let end = |r: Result<verify::Ran, String>| match r {
            Ok(r) => VerifyEnd { rc: r.rc, class: r.class, detail: String::new() },
            // Refused or not runnable (no command): nothing ran, so no fix hop can help.
            Err(detail) => VerifyEnd { rc: 1, class: "hostlab", detail },
        };
        let slice = end(verify::run(wt, Level::Slice, &env, &log));
        // verify-pr once the slice is green; skipped when undeclared, so a lone `verify:` runs once.
        let pr_declared = std::env::var("ORCH_VERIFY").map_or(true, |v| v.is_empty()) && verify::level_declared(wt, Level::Pr);
        if slice.rc == 0 && pr_declared {
            return end(verify::run(wt, Level::Pr, &env, &log));
        }
        slice
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_stale_merged_pr_never_ends_a_rerun() {
        let list = json!([{"number": 3, "state": "MERGED", "headRefOid": "old"}, {"number": 5, "state": "CLOSED", "headRefOid": "x"}]);
        // No commit made by this run yet: nothing matches.
        assert_eq!(pick_pr(&list, None), None);
        // Commits made, but not the merged head: still stale.
        assert_eq!(pick_pr(&list, Some("new")), None);
        // The run's own head was merged by the maintainer.
        assert_eq!(pick_pr(&list, Some("old")), Some(Pr { number: 3, state: "MERGED".into() }));
        // An OPEN PR wins over a merged one, whatever the order.
        let both = json!([{"number": 3, "state": "MERGED", "headRefOid": "old"}, {"number": 9, "state": "OPEN", "headRefOid": "new"}]);
        assert_eq!(pick_pr(&both, None), Some(Pr { number: 9, state: "OPEN".into() }));
    }
}

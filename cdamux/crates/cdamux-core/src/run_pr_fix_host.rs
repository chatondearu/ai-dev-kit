//! The real [`Host`] of `cdamux run --mode pr-fix`: `gh` for the PR, `git worktree` for the
//! checkout, the worker helpers of [`crate::worker_git`] for fetch and push (hardened git
//! pinned to the git dirs recorded before the agent ran, ADR-019, ADR-028), the untrusted
//! verify of [`crate::verify`] (#720). The agent is the client of `--agent` / `ORCH_AGENT`,
//! launched in the worktree by [`crate::launch`] (boundary, trust preflight, tier, print mode).

use crate::launch::Resolved;
use crate::pr_watch::{self, HeadWait};
use crate::run_agent;
use crate::run_issue_host::RunHost;
use crate::run_loop::{self, AgentEnd, ExitClass, VerifyEnd};
use crate::run_pr_fix::{Host, PrMeta};
use crate::run_prep;
use crate::run_review::{self, DiffClass, ReviewConfig, ReviewEnd};
use crate::run_ship::Ship;
use crate::run_steer::Target;
use crate::task::{self, NewTask};
use crate::verify::{self, Level, VerifyEnv};
use crate::worker_git::{self, WorkerRepo};
use serde_json::Value;
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $num: Int!) {
  repository(owner: $owner, name: $repo) { pullRequest(number: $num) {
    reviewThreads(first: 100) { nodes { isResolved path line
      comments(first: 20) { nodes { author { login } authorAssociation body } } } } } } }";

pub struct GhHost {
    repo: PathBuf,
    client: Resolved,
    /// Recorded when the worktree is ready, before the agent runs.
    worker: RefCell<Option<WorkerRepo>>,
    default: RefCell<String>,
    /// Why the last fix or reviewer launch was refused; `None` once one started.
    refused: RefCell<Option<String>>,
    /// Log of the last review, when it left points to card.
    cards: RefCell<Option<PathBuf>>,
    /// Log of the last agent hop.
    agent_log: RefCell<PathBuf>,
}

impl GhHost {
    pub fn new(repo: PathBuf, client: Resolved) -> Self {
        Self { repo, client, worker: RefCell::default(), default: RefCell::default(), refused: RefCell::default(), cards: RefCell::default(), agent_log: RefCell::default() }
    }

    /// The reviewer of an issue run, pointed at this PR; its logs stay outside the PR tree.
    fn reviewer(&self, pr: u64) -> RunHost {
        let head_ref = self.worker.borrow().as_ref().map(|w| w.git.branch.clone()).unwrap_or_default();
        let default = self.default.borrow().clone();
        let agents = crate::load_config().map(|c| c.agents).unwrap_or_default();
        let run = std::env::var("ORCH_RUN_ID").unwrap_or_default();
        RunHost::for_pr(self.repo.clone(), pr, head_ref, default, &run, self.client.clone(), agents)
    }

    /// `gh` in the repo; `(success, stdout)`, stderr kept in the error.
    fn gh_raw(&self, args: &[&str], stdin: Option<&str>) -> Result<(bool, String), String> {
        let mut cmd = Command::new("gh");
        cmd.args(args)
            .current_dir(&self.repo)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("cannot run gh: {e}"))?;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() && stdout.trim().is_empty() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok((out.status.success(), stdout))
    }

    fn gh_json(&self, args: &[&str]) -> Result<Value, String> {
        match self.gh_raw(args, None)? {
            (true, out) => serde_json::from_str(&out).map_err(|e| format!("gh answered no JSON: {e}")),
            (false, _) => Err(format!("gh {} failed", args.first().copied().unwrap_or(""))),
        }
    }

    fn worker(&self) -> Result<WorkerRepo, String> {
        self.worker.borrow().clone().ok_or_else(|| "no worktree recorded".to_string())
    }
}

/// `ORCH_ALLOW_NO_CHECKS=1`, or an `orch: allow-no-checks` line in the repo's AGENTS.md.
fn allow_no_checks(repo: &Path) -> bool {
    if std::env::var("ORCH_ALLOW_NO_CHECKS").as_deref() == Ok("1") {
        return true;
    }
    std::fs::read_to_string(repo.join("AGENTS.md")).is_ok_and(|t| {
        t.lines().any(|l| {
            l.trim_start().to_ascii_lowercase().strip_prefix("orch:").is_some_and(|r| {
                r.trim_start().strip_prefix("allow-no-checks").is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
            })
        })
    })
}

/// `git -C dir`, stdout on success, else stderr. No repo hook or fsmonitor program runs
/// (also in the `git status` that `worktree remove` starts).
fn git_out(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Git checks a branch out in one worktree only: refuse, before anything is created, when a
/// worktree other than `own` (an issue run keeps its one) holds `head_ref`.
fn free_head_ref(repo: &Path, own: &Path, head_ref: &str) -> Result<(), String> {
    // A worktree dir deleted by hand must not keep holding the branch.
    let _ = git_out(repo, &["worktree", "prune"]);
    let list = git_out(repo, &["worktree", "list", "--porcelain"])?;
    let held = format!("branch refs/heads/{head_ref}");
    let own = run_prep::canonical_dir(own);
    let holder = list
        .split("\n\n")
        .filter(|entry| entry.lines().any(|l| l == held))
        .filter_map(|entry| entry.lines().find_map(|l| l.strip_prefix("worktree ")))
        .find(|p| run_prep::canonical_dir(Path::new(p)) != own);
    match holder {
        Some(p) => Err(format!("branch {head_ref} is checked out in {p}; remove that worktree or switch its branch, then run again")),
        None => Ok(()),
    }
}

/// Remove a `pr-N-fix` worktree left on another branch than `head_ref`, so the next checkout
/// starts clean. Work is never discarded: a detached HEAD or uncommitted files refuse.
fn drop_stale_worktree(repo: &Path, path: &Path, head_ref: &str) -> Result<(), String> {
    if !path.join(".git").is_file() {
        return Ok(());
    }
    let wt = path.canonicalize().map_err(|e| e.to_string())?;
    let p = wt.display().to_string();
    let git = worker_git::read_git_record(&wt).ok_or_else(|| format!("leftover worktree {p} has a detached HEAD (a stopped rebase?); not replacing it"))?;
    if git.branch == head_ref {
        return Ok(());
    }
    // An agent may have written there: same checks as before any git of a worker repo.
    worker_git::check_repo(&WorkerRepo { worktree: wt, git, default: String::new() })?;
    git_out(repo, &["worktree", "remove", &p]).map(drop).map_err(|e| format!("leftover worktree {p} is not replaced: {e}"))
}

/// A `cda-dev` prompt (`file`): the `env` override, else the kit's prompt in the repo, else in
/// the Claude config dir the kit is installed to.
pub(crate) fn template_candidates(repo: &Path, env: &str, file: &str) -> Vec<PathBuf> {
    let mut c: Vec<PathBuf> = std::env::var_os(env).map(PathBuf::from).into_iter().collect();
    c.push(repo.join("skills/core/cda-dev/prompts").join(file));
    let cfg = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")));
    c.extend(cfg.map(|d| d.join("skills/cda-dev/prompts").join(file)));
    c
}

impl Host for GhHost {
    fn meta(&self, pr: u64) -> Result<PrMeta, String> {
        let v = self.gh_json(&["pr", "view", &pr.to_string(), "--json", "headRefName,headRefOid,isCrossRepository,state"])?;
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let cross = v["isCrossRepository"].as_bool().ok_or("isCrossRepository missing")?;
        Ok(PrMeta { head_ref: text("headRefName"), head_oid: text("headRefOid"), cross, state: text("state") })
    }

    fn default_branch(&self) -> Result<String, String> {
        let v = self.gh_json(&["repo", "view", "--json", "defaultBranchRef"])?;
        let name = v["defaultBranchRef"]["name"].as_str().unwrap_or("").to_string();
        *self.default.borrow_mut() = name.clone();
        Ok(name)
    }

    fn feedback_raw(&self, pr: u64) -> Result<(Value, Value), String> {
        let num = pr.to_string();
        let view = self.gh_json(&["pr", "view", &num, "--json", "reviews,comments,commits"])?;
        let threads = self.gh_json(&[
            "api", "graphql", "-F", "owner={owner}", "-F", "repo={repo}", "-F", &format!("num={num}"), "-f", &format!("query={THREADS_QUERY}"),
        ])?;
        Ok((view, threads))
    }

    fn checks_green(&self, pr: u64) -> bool {
        // `gh pr checks` exits non-zero while checks fail or wait but still prints the JSON.
        let Ok((_, out)) = self.gh_raw(&["pr", "checks", &pr.to_string(), "--json", "name,state,bucket"], None) else {
            return false;
        };
        match serde_json::from_str::<Value>(&out).ok().as_ref().and_then(Value::as_array) {
            Some(checks) if checks.is_empty() => allow_no_checks(&self.repo),
            Some(checks) => checks.iter().all(|c| matches!(c["bucket"].as_str(), Some("pass" | "skipping"))),
            None => false,
        }
    }

    fn checkout(&self, pr: u64, meta: &PrMeta) -> Result<PathBuf, String> {
        let path = run_prep::worktree_path(&self.repo, &format!("pr-{pr}"), "fix");
        free_head_ref(&self.repo, &path, &meta.head_ref)?;
        drop_stale_worktree(&self.repo, &path, &meta.head_ref)?;
        if !path.exists() {
            let min: u64 = std::env::var("ORCH_MIN_FREE_GIB").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
            let orch = self.repo.join(".orch");
            run_prep::disk_check(run_prep::free_kib(&orch), min, run_prep::checkout_kib(&self.repo), &orch)?;
            std::fs::create_dir_all(path.parent().unwrap_or(&self.repo)).map_err(|e| e.to_string())?;
            let p = path.to_string_lossy().into_owned();
            let checked_out = git_out(&self.repo, &["worktree", "add", "--detach", &p, "HEAD"]).is_ok()
                && self.gh_raw_in(&path, &["pr", "checkout", &pr.to_string()]);
            if !checked_out {
                let _ = git_out(&self.repo, &["worktree", "remove", "--force", &p]);
                let _ = std::fs::remove_dir_all(&path);
                return Err(format!("cannot check out PR {pr} at {p}"));
            }
        }
        run_prep::worktree_bootstrap(&self.repo, &path, false);
        let wt = path.canonicalize().map_err(|e| e.to_string())?;
        let git = worker_git::read_git_record(&wt).ok_or("the PR worktree is no linked worktree on a branch")?;
        if git.branch != meta.head_ref {
            return Err(format!("the worktree is on {}, not on the PR head ref {}; not pushing there", git.branch, meta.head_ref));
        }
        *self.worker.borrow_mut() = Some(WorkerRepo { worktree: wt.clone(), git, default: self.default.borrow().clone() });
        Ok(wt)
    }

    fn head_oid(&self, _wt: &Path) -> Result<String, String> {
        worker_git::rev_parse(&self.worker()?, "HEAD")
    }

    fn tree(&self, _wt: &Path) -> Result<worker_git::TreeState, String> {
        worker_git::tree_state(&self.worker()?)
    }

    fn last_output(&self) -> String {
        let log = self.agent_log.borrow();
        let text = std::fs::read_to_string(log.as_path()).unwrap_or_default();
        // The log holds the client's stream JSON: quote what the agent said, not its envelope.
        let text = match crate::adapter::get(&self.client.client) {
            Some(a) => crate::adapter::stream::plain_text(a, &text),
            None => text,
        };
        let text = text.trim_end();
        // Short enough for the path to fit in the line the run prints.
        let start = text.char_indices().rev().nth(399).map_or(0, |(i, _)| i);
        if text.is_empty() {
            String::new()
        } else {
            format!("{} (log: {})", &text[start..], log.display())
        }
    }

    fn prompt_template(&self) -> Result<String, String> {
        let tried = template_candidates(&self.repo, "ORCH_PR_FIX_PROMPT", "pr-fix.md");
        let found = tried.iter().find_map(|p| std::fs::read_to_string(p).ok().map(|t| (p, t)));
        match found {
            Some((p, t)) if t.trim().is_empty() => Err(format!("{} is empty", p.display())),
            Some((_, t)) => Ok(t),
            None => Err(format!("no pr-fix prompt (tried {}; ORCH_PR_FIX_PROMPT overrides)", tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))),
        }
    }

    fn steer_target(&self, pr: u64) -> Option<Target> {
        let mut extra = serde_json::Map::new();
        extra.insert("kind".into(), Value::from("pr-fix"));
        let run = std::env::var("ORCH_RUN_ID").ok().filter(|r| !r.is_empty());
        let task = task::create(NewTask { title: format!("pr-fix {pr}"), run: run.clone(), repo: Some(self.repo.display().to_string()), extra, ..Default::default() }).ok()?;
        Some(Target { dir: crate::log::log_dir().ok()?, task, run: run.unwrap_or_default(), run_dir: self.repo.join(".orch/run"), wid: format!("pr-{pr}") })
    }

    fn agent(&self, wt: &Path, prompt: &Path, iter: u32, interrupt: &dyn Fn() -> bool) -> AgentEnd {
        let log = wt.join(".orch/verify.log");
        // Hops after the first get the tail of the failed verify (`orch_verify_retry_prompt`).
        let input = if iter > 1 { verify::write_retry_prompt(prompt, wt, &log, false).unwrap_or_else(|_| prompt.to_path_buf()) } else { prompt.to_path_buf() };
        let head_ref = self.worker.borrow().as_ref().map(|w| w.git.branch.clone()).unwrap_or_default();
        let agents = crate::load_config().map(|c| c.agents).unwrap_or_default();
        let wt_env = wt.to_string_lossy();
        let env = [("ORCH_WT", wt_env.as_ref()), ("ORCH_ROLE", "pr-fix"), ("ORCH_PUSH_BRANCH", head_ref.as_str())];
        // Outside the PR tree: a link committed there must not redirect what we write.
        let name = wt.file_name().unwrap_or_default().to_string_lossy();
        // The review fix hop keeps the log of the first hop.
        let hop = if prompt.ends_with("fix-prompt.md") { "review-fix".to_string() } else { iter.to_string() };
        let agent_log = self.repo.join(format!(".orch/run/{name}-agent-{hop}.log"));
        *self.agent_log.borrow_mut() = agent_log.clone();
        // A steer stops the agent (rc 1); the loop reads the class from the steer.
        let started = run_agent::run(
            // The review fix passes `iter` 1: only the loop's own retry is past it.
            &run_agent::Hop { role: "pr-fix", retry: iter > 1, client: &self.client, agents: &agents, repo: &self.repo, cwd: wt, prompt: &input, env: &env, log: &agent_log },
            interrupt,
        );
        let (rc, refused) = match started {
            Ok(rc) => (rc, None),
            Err(why) => (127, Some(why)),
        };
        *self.refused.borrow_mut() = refused.clone();
        AgentEnd { rc, agent_ok: wt.join(".orch/agent-ok").exists(), silent: None, refused }
    }

    fn agent_exit(&self, wt: &Path, rc: i32, class: ExitClass) {
        run_loop::emit_agent_exit(wt, rc, class);
    }

    fn verify(&self, wt: &Path) -> VerifyEnd {
        let mut env = VerifyEnv::from_env();
        env.untrusted = true;
        match verify::run(wt, Level::Slice, &env, &wt.join(".orch/verify.log")) {
            Ok(r) => VerifyEnd { rc: r.rc, class: r.class, detail: String::new() },
            // Refused or not runnable: nothing ran, so no fix hop can help (fail closed).
            Err(detail) => VerifyEnd { rc: 1, class: "hostlab", detail },
        }
    }

    fn remote_moved(&self, _wt: &Path, head_ref: &str) -> Result<bool, String> {
        let repo = self.worker()?;
        worker_git::worker_fetch(&WorkerRepo { default: head_ref.to_string(), ..repo.clone() })?;
        let tracked = format!("refs/remotes/origin/{head_ref}");
        Ok(!worker_git::is_ancestor(&repo, &tracked, "HEAD")?)
    }

    fn push(&self, _wt: &Path, head_ref: &str) -> Result<(), String> {
        let repo = self.worker()?;
        if repo.git.branch != head_ref {
            return Err(format!("worktree branch {} is not the PR head ref {head_ref}", repo.git.branch));
        }
        worker_git::worker_push(&repo, false).map(|_| ())
    }

    fn comment(&self, pr: u64, body: &str) -> Result<(), String> {
        let num = pr.to_string();
        // The agent may have posted the same summary itself (prompts/pr-fix.md): once is enough.
        let posted = self.gh_json(&["pr", "view", &num, "--json", "comments"])?;
        if posted["comments"].as_array().is_some_and(|c| c.iter().any(|c| c["body"].as_str().is_some_and(|b| b.trim() == body.trim()))) {
            return Ok(());
        }
        // The body goes on stdin: gh never opens a file the sandboxed agent could swap.
        self.gh_raw(&["pr", "comment", &num, "--body-file", "-"], Some(body)).and_then(|(ok, _)| ok.then_some(()).ok_or_else(|| "gh pr comment failed".into()))
    }

    fn root(&self) -> PathBuf {
        crate::merge::repo_root(&self.repo)
    }

    fn diff_class(&self, wt: &Path) -> Result<DiffClass, String> {
        let base = format!("origin/{}", self.default.borrow());
        run_review::diff_files(wt, &base).map(|files| run_review::classify(&files, &ReviewConfig::from_env()))
    }

    fn pr_head(&self, pr: u64) -> String {
        pr_watch::read_head(&self.root(), pr)
    }

    fn wait_head(&self, pr: u64, new: &str, old: &str) -> bool {
        let (wait, poll) = pr_watch::head_poll_env();
        let sleep = |d: std::time::Duration| {
            std::thread::sleep(d);
            Ok::<(), ()>(())
        };
        matches!(pr_watch::wait_head(new, old, wait, poll, || self.pr_head(pr), sleep), Ok(HeadWait::Reached))
    }

    fn review(&self, pr: u64, round: u32) -> ReviewEnd {
        let reviewer = self.reviewer(pr);
        let end = reviewer.review(pr, round);
        *self.refused.borrow_mut() = reviewer.refused.take();
        *self.cards.borrow_mut() = reviewer.cards.take();
        end
    }

    fn review_cards(&self) -> Option<PathBuf> {
        self.cards.borrow().clone()
    }

    fn preflight(&self) -> Option<String> {
        crate::run_issue_host::guard_refusal(&self.client.client)
    }

    fn refusal(&self) -> Option<String> {
        self.refused.borrow().clone()
    }

    fn review_notes(&self, pr: u64, round: u32) -> String {
        let text = std::fs::read_to_string(self.reviewer(pr).review_log(round)).unwrap_or_default();
        let start = text.char_indices().rev().nth(4000).map_or(0, |(i, _)| i);
        text[start..].to_string()
    }

    fn watch(&self, pr: u64) -> pr_watch::Outcome {
        let root = self.root();
        pr_watch::Watcher::new(&root, pr, pr_watch::WatchEnv::read(&root)).watch()
    }
}

impl GhHost {
    /// `gh` run in `dir` (the new worktree), exit status only.
    fn gh_raw_in(&self, dir: &Path, args: &[&str]) -> bool {
        Command::new("gh")
            .args(args)
            .current_dir(dir)
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_output_quotes_the_words_of_a_stream_json_log() {
        let dir = tempfile::tempdir().unwrap();
        let client = Resolved { client: "claude".into(), command: "claude".into(), source: crate::launch::Source::Flag };
        let host = GhHost::new(dir.path().into(), client);
        let log = dir.path().join("agent.log");
        std::fs::write(&log, "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"I gave up\"}]}}\n").unwrap();
        *host.agent_log.borrow_mut() = log.clone();
        assert_eq!(host.last_output(), format!("I gave up (log: {})", log.display()));
    }
}

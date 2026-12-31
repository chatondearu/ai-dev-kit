//! `cdamux merge` (PLAN-680 slice 3, ADR-032): the one command that writes the default
//! branch. Port of the former bash merge command, same exit codes and refusal text (rebase
//! merges only, mergeable gate, `--match-head-commit`, auto-rebase of a PR head that lacks
//! `origin/<base>`), plus the ADR-016 meta allowlist on the PR files and on
//! the fetched head's diff. In every mode the review verdict of the PR must be `approved` or
//! `skipped` for the fetched head (ADR-033 decision 6, amended for #1038): `--allow-paths any`
//! lifts the path limit only, and `--no-verdict <reason>` is the logged human override.
//!
//! Exit codes: 0 merged, 1 refused, 2 usage, 75 merge lock held. Every gh/git call runs in
//! the repo root with `GH_REPO` cleared, so gh never resolves another repo.

use crate::lock::{self, LockError, EXIT_LOCK_HELD};
use crate::log::{emit, NewEvent};
use crate::pr_watch::{read_head, wait_head, HeadWait};
use crate::run_review::{merge_allowed, pr_verdict, record_verdict, PrVerdict, Verdict};
use crate::secrets::{self, SecretsConfig};
use crate::verify::{self, Level, Resolved, VerifyEnv};
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const EXIT_REFUSED: u8 = 1;
pub const EXIT_USAGE: u8 = 2;

/// Which PR paths may be merged: the ADR-016 foam allowlist (default), or anything (a
/// maintainer merging a code PR by hand).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paths {
    Foam,
    Any,
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub paths: Paths,
    /// Refuse a PR that is behind `origin/<base>` instead of rebasing it.
    pub no_rebase: bool,
    /// Merge without reading the review verdict, for this reason (`--no-verdict`). The caller
    /// has checked that no worker asks.
    pub no_verdict: Option<String>,
}

/// Merge and CI knobs from the environment (names kept from the former bash), read once.
#[derive(Clone, Debug)]
struct Env {
    rebase_wait: Duration,
    rebase_poll: Duration,
    rebase_verify: String,
    verify_timeout: Duration,
    mergeable_wait: Duration,
    mergeable_poll: Duration,
    ci_timeout: Duration,
    ci_poll: Duration,
    ci_no_checks_grace: Duration,
    allow_no_checks: bool,
}

impl Env {
    fn read(repo: &Path) -> Self {
        let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let secs = |k: &str, d: f64| Duration::from_secs_f64(var(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 0.0).unwrap_or(d));
        Self {
            rebase_wait: secs("ORCH_MERGE_REBASE_WAIT", 60.0),
            rebase_poll: secs("ORCH_MERGE_REBASE_POLL", 1.0),
            rebase_verify: var("ORCH_MERGE_REBASE_VERIFY").unwrap_or_default(),
            // `inf` or a huge value would panic in `from_secs_f64`: it gets the default.
            verify_timeout: var("ORCH_MERGE_VERIFY_TIMEOUT")
                .and_then(|v| v.parse::<f64>().ok())
                .and_then(|v| Duration::try_from_secs_f64(v).ok())
                .unwrap_or(Duration::from_secs(1800)),
            mergeable_wait: secs("ORCH_MERGEABLE_WAIT", 60.0),
            mergeable_poll: secs("ORCH_MERGEABLE_POLL", 5.0),
            ci_timeout: secs("ORCH_CI_TIMEOUT", 1800.0),
            ci_poll: secs("ORCH_CI_POLL", 5.0),
            ci_no_checks_grace: secs("ORCH_CI_NO_CHECKS_GRACE", 60.0),
            allow_no_checks: var("ORCH_ALLOW_NO_CHECKS").as_deref() == Some("1") || agents_allow_no_checks(repo),
        }
    }
}

/// `orch: allow-no-checks` in the checkout's AGENTS.md (`orch_apply_agents_orch_flags`),
/// never read from a PR tree.
pub(crate) fn agents_allow_no_checks(repo: &Path) -> bool {
    let Ok(text) = fs::read_to_string(repo.join("AGENTS.md")) else { return false };
    text.lines().any(|l| {
        let l = l.trim_start();
        let Some(rest) = l.get(..5).filter(|h| h.eq_ignore_ascii_case("orch:")).map(|_| l[5..].trim_start()) else {
            return false;
        };
        rest.get(..15).is_some_and(|h| h.eq_ignore_ascii_case("allow-no-checks"))
            && !rest[15..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
    })
}

// --- ADR-016 allowlist -----------------------------------------------------------------

/// True for an ADR-016 allowlist path. Never: `foam/out-of-scope.md` (product scope), and
/// `foam/features/**` (removed, #765) so stale branches cannot re-add it.
pub fn path_allowed(p: &str) -> bool {
    let p = p.strip_prefix("./").unwrap_or(p);
    let under = |dir: &str| p == dir || p.strip_prefix(dir).is_some_and(|r| r.starts_with('/'));
    if p.is_empty() || p == "foam/out-of-scope.md" || under("foam/features") {
        return false;
    }
    under("prd") || under("plans") || under("foam")
}

/// At least one path, and every one allowlisted (empty fails closed).
pub fn paths_allowlisted<S: AsRef<str>>(paths: &[S]) -> bool {
    let mut any = false;
    for p in paths.iter().map(AsRef::as_ref).filter(|p| !p.is_empty()) {
        any = true;
        if !path_allowed(p) {
            return false;
        }
    }
    any
}

/// Paths GitHub will merge: the PR's file names plus the old path of a rename. `None` when
/// the list could not be read.
pub fn pr_paths(repo: &Path, pr: u64) -> Option<Vec<String>> {
    let n = pr.to_string();
    let names = run_in(repo, "gh", &["pr", "diff", &n, "--name-only", "--color=never"]);
    let patch = run_in(repo, "gh", &["pr", "diff", &n, "--color=never"]);
    names.ok.then(|| {
        names
            .stdout
            .lines()
            .map(str::to_string)
            .chain(patch.stdout.lines().filter_map(|l| l.strip_prefix("rename from ").map(str::to_string)))
            .filter(|l| !l.is_empty())
            .collect()
    })
}

// --- process helpers -------------------------------------------------------------------

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNAL.store(sig, Ordering::SeqCst);
}

/// Catch INT/TERM/HUP/QUIT so the temp worktree is removed (the merge lock is a flock: the
/// kernel drops it with the process) and the verify, in its own process group, does not
/// outlive us. The handler only sets a flag, checked by [`nap`] and between steps. A signal
/// already ignored (`nohup`) stays ignored. Dropping the value restores what was there, for
/// a caller that goes on after the merge.
pub(crate) struct SignalFlag(Vec<(libc::c_int, libc::sighandler_t)>);

impl SignalFlag {
    /// The signal caught since [`SignalFlag::install`].
    pub(crate) fn caught() -> Option<i32> {
        Some(SIGNAL.load(Ordering::SeqCst)).filter(|s| *s != 0)
    }

    pub(crate) fn install() -> Self {
        SIGNAL.store(0, Ordering::SeqCst);
        let flag = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        let install = |sig| {
            // SAFETY: the handler only stores into an atomic.
            let old = unsafe { libc::signal(sig, flag) };
            if old == libc::SIG_IGN {
                // SAFETY: restores the disposition just replaced.
                unsafe { libc::signal(sig, old) };
            }
            (sig, old)
        };
        SignalFlag([libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT].map(install).to_vec())
    }
}

impl Drop for SignalFlag {
    fn drop(&mut self) {
        for &(sig, old) in &self.0 {
            // SAFETY: restores the disposition found at install.
            unsafe { libc::signal(sig, old) };
        }
    }
}

/// For a caller of [`run_merge`] that goes on: deliver again the signal that stopped the
/// merge, so it ends the process as it would have outside it.
pub fn raise_stop_signal() {
    let sig = SIGNAL.load(Ordering::SeqCst);
    if sig != 0 {
        // SAFETY: raising a signal in our own process.
        unsafe { libc::raise(sig) };
    }
}

/// Why a merge stopped: a refusal reason (exit 1), or a caught signal (exit 128 + signal).
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Refuse(String),
    Signal(i32),
}

impl From<String> for Stop {
    fn from(s: String) -> Self {
        Stop::Refuse(s)
    }
}

fn refuse<T>(reason: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Refuse(reason.into()))
}

fn check_signal() -> Result<(), Stop> {
    match SIGNAL.load(Ordering::SeqCst) {
        0 => Ok(()),
        s => Err(Stop::Signal(s)),
    }
}

/// Sleep `d` in short slices so a signal ends the wait within 100 ms.
fn nap(d: Duration) -> Result<(), Stop> {
    let end = Instant::now() + d;
    loop {
        check_signal()?;
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

pub(crate) struct Out {
    pub(crate) ok: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Out {
    pub(crate) fn line(&self) -> &str {
        self.stdout.trim()
    }
}

pub(crate) fn run_in(dir: &Path, prog: &str, args: &[&str]) -> Out {
    let out = Command::new(prog)
        .args(args)
        .current_dir(dir)
        .env("GH_REPO", "")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(o) => Out {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => Out { ok: false, stdout: String::new(), stderr: format!("{prog}: {e}") },
    }
}

/// Main checkout of `dir` (`orch_repo_root`): a linked worktree resolves to its main one.
pub fn repo_root(dir: &Path) -> PathBuf {
    let top = run_in(dir, "git", &["rev-parse", "--show-toplevel"]);
    if !top.ok {
        return fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    }
    let top = PathBuf::from(top.line());
    let abs = |what: &str| {
        let p = PathBuf::from(run_in(&top, "git", &["rev-parse", what]).line());
        fs::canonicalize(if p.is_absolute() { p.clone() } else { top.join(p) }).ok()
    };
    match (abs("--git-common-dir"), abs("--git-dir")) {
        (Some(common), Some(git)) if common != git => common.parent().map(Path::to_path_buf).unwrap_or(top),
        _ => top,
    }
}

// --- CI and mergeable ------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Checks {
    Green,
    Red,
    None,
    Pending,
}

impl Checks {
    fn as_str(self) -> &'static str {
        match self {
            Checks::Green => "green",
            Checks::Red => "red",
            Checks::None => "none",
            Checks::Pending => "pending",
        }
    }
}

/// Real `gh pr checks` on a PR without checks: exit 1, empty stdout, "no checks reported".
/// Also the answer right after a push, so callers wait a grace period before they read it as `[]`.
pub(crate) fn no_checks_reported(ok: bool, stdout: &str, stderr: &str) -> bool {
    !ok && stdout.trim().is_empty() && stderr.contains("no checks reported")
}

/// `_orch_pr_checks_classify` on the JSON of `gh pr checks --json name,state,bucket`.
pub(crate) fn classify_checks(json: &str, allow_none: bool) -> Checks {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return Checks::Pending };
    if items.is_empty() {
        return if allow_none { Checks::Green } else { Checks::None };
    }
    let field = |i: &Value, k: &str| i[k].as_str().unwrap_or("").to_string();
    if items.iter().any(|i| field(i, "bucket") == "fail" || field(i, "state") == "FAILURE") {
        return Checks::Red;
    }
    let pending = |i: &Value| {
        field(i, "bucket") == "pending" || ["PENDING", "IN_PROGRESS", "QUEUED"].contains(&field(i, "state").as_str())
    };
    if items.iter().any(pending) {
        return Checks::Pending;
    }
    // `skipping` is a skipped or neutral run: nothing left to wait for.
    let done = |i: &Value| ["pass", "skipping"].contains(&field(i, "bucket").as_str());
    if items.iter().all(done) { Checks::Green } else { Checks::Pending }
}

// --- the merge -------------------------------------------------------------------------

pub struct Merger {
    repo: PathBuf,
    pr: u64,
    opts: Opts,
    env: Env,
    /// [`Merger::checks_now`] already waited the no-checks grace and saw none.
    grace_spent: Cell<bool>,
}

/// Temp worktree of the rebase; removed on drop, also on an early return.
struct TempWt {
    repo: PathBuf,
    path: PathBuf,
}

impl Drop for TempWt {
    fn drop(&mut self) {
        let p = self.path.display().to_string();
        let _ = run_in(&self.repo, "git", &["worktree", "remove", "--force", &p]);
        let _ = fs::remove_dir_all(&self.path);
        let _ = run_in(&self.repo, "git", &["worktree", "prune"]);
    }
}

/// True when every path is docs (no code to verify); no path is true.
fn docs_only(paths: &str) -> bool {
    paths.lines().all(|p| p.is_empty() || p.ends_with(".md") || ["doc/", "docs/", "foam/"].iter().any(|d| p.starts_with(d)))
}

impl Merger {
    /// `repo` is any directory of the repo; it resolves to the main checkout.
    pub fn new(repo: &Path, pr: u64, opts: Opts) -> Self {
        let repo = repo_root(repo);
        let env = Env::read(&repo);
        Self { repo, pr, opts, env, grace_spent: Cell::new(false) }
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    fn gh(&self, args: &[&str]) -> Out {
        run_in(&self.repo, "gh", args)
    }

    fn git(&self, args: &[&str]) -> Out {
        run_in(&self.repo, "git", args)
    }

    fn pr_event(&self, action: &str, head: &str, extra: Value) {
        let mut data = json!({"action": action, "number": self.pr, "head": head,
            "allowlist": self.opts.paths == Paths::Foam});
        if let (Some(d), Some(e)) = (data.as_object_mut(), extra.as_object()) {
            d.extend(e.clone());
        }
        let mut ev = NewEvent::new("pr", data);
        ev.run = std::env::var("ORCH_RUN_ID").ok().filter(|r| !r.is_empty());
        ev.repo = Some(self.repo.display().to_string());
        if action == "merge" && extra["ok"] == json!(true) {
            ev = ev.idem(format!("pr.merge:{}#{}:{head}", self.repo.display(), self.pr));
        }
        emit(ev.client("cdamux-merge"));
    }

    /// Merge the PR; the caller holds the merge lock. `Ok` carries the merged head.
    pub fn merge(&self) -> Result<String, Stop> {
        check_signal()?;
        let n = self.pr.to_string();
        let view = |field: &str| self.gh(&["pr", "view", &n, "--json", field, "-q", &format!(".{field}")]);
        let (head, base) = (view("headRefName").line().to_string(), view("baseRefName").line().to_string());
        if head.is_empty() || base.is_empty() {
            return refuse("PR metadata unreadable");
        }
        if head == base {
            return refuse(format!("head is the base branch {base}"));
        }
        let allowed = self.gh(&["repo", "view", "--json", "rebaseMergeAllowed", "-q", ".rebaseMergeAllowed"]);
        if allowed.line() != "true" {
            let seen = if allowed.line().is_empty() { "unreadable" } else { allowed.line() };
            return refuse(format!("the repo does not allow rebase merges (rebaseMergeAllowed={seen})"));
        }
        if !self.git(&["fetch", "-q", "origin", &base, &head]).ok {
            return refuse(format!("git fetch origin {base} {head} failed"));
        }
        let rev = self.git(&["rev-parse", &format!("origin/{head}")]);
        if !rev.ok {
            return refuse(format!("cannot read origin/{head}"));
        }
        let mut oid = rev.line().to_string();
        if self.opts.paths == Paths::Foam {
            self.gate_allowlist(&base, &oid)?;
        }
        self.gate_secrets(&base, &oid)?;
        match &self.opts.no_verdict {
            Some(reason) => self.override_verdict(&oid, reason)?,
            None => self.gate_verdict(&oid, &base)?,
        }
        let behind = !self.git(&["merge-base", "--is-ancestor", &format!("origin/{base}"), &oid]).ok;
        if behind {
            if self.opts.no_rebase {
                return refuse(format!("behind origin/{base} and --no-rebase is set: the author rebases"));
            }
            let new = self.rebase_publish(&head, &base, &oid)?;
            self.pr_event("update", &new, json!({"from": oid}));
            oid = new;
        }
        let (m, ok) = self.mergeable()?;
        self.pr_event("mergeable", &oid, json!({"mergeable": m, "ok": ok}));
        if !ok {
            return refuse(format!("not mergeable (mergeable={m})"));
        }
        // A rebased head was watched by `rebase_publish`; any other head is read here.
        if !behind {
            self.gate_checks(&oid)?;
        }
        // The last point where a cancel still counts: the merge cannot be undone.
        check_signal()?;
        let merged = self.gh(&["pr", "merge", &n, "--rebase", "--match-head-commit", &oid]);
        if !merged.ok {
            let why = merged.stderr.lines().last().unwrap_or("").trim().to_string();
            self.pr_event("merge", &oid, json!({"ok": false, "reason": why}));
            return refuse(if why.is_empty() {
                "gh pr merge --rebase failed".to_string()
            } else {
                format!("gh pr merge --rebase failed: {why}")
            });
        }
        self.pr_event("merge", &oid, json!({"ok": true}));
        eprintln!("merge-lock: merged PR #{n} ({head} at {oid}, --rebase)");
        Ok(oid)
    }

    /// ADR-032 decision 4 for a head this command did not push: green, or no checks with
    /// allow-no-checks. One reading: pending checks are refused, not waited for under the lock.
    fn gate_checks(&self, oid: &str) -> Result<(), Stop> {
        let st = self.checks_now()?;
        self.pr_event("checks", oid, json!({"state": st.as_str()}));
        if st != Checks::Green {
            return refuse(format!("checks {} on the head {oid}", st.as_str()));
        }
        Ok(())
    }

    /// ADR-016: the GitHub PR files and the diff of the fetched head must both be inside
    /// the allowlist. A rename's old path counts (`--no-renames`, `rename from`).
    fn gate_allowlist(&self, base: &str, oid: &str) -> Result<(), Stop> {
        let Some(pr_paths) = pr_paths(&self.repo, self.pr) else { return refuse("could not list the PR files") };
        if !paths_allowlisted(&pr_paths) {
            self.pr_event("allowlist", oid, json!({"ok": false, "scope": "pr"}));
            return refuse("PR diff outside ADR-016 allowlist (merge with --allow-paths any to bypass)");
        }
        let mb = self.git(&["merge-base", &format!("origin/{base}"), oid]);
        let local = if mb.ok { self.git(&["diff", "--name-only", "--no-renames", mb.line(), oid]) } else { mb };
        let local_paths: Vec<&str> = local.stdout.lines().collect();
        if !local.ok || !paths_allowlisted(&local_paths) {
            self.pr_event("allowlist", oid, json!({"ok": false, "scope": "head"}));
            return refuse("worktree diff outside ADR-016 allowlist (merge with --allow-paths any to bypass)");
        }
        self.pr_event("allowlist", oid, json!({"ok": true}));
        Ok(())
    }

    /// Decision D6: no commit that would land holds a secret the host config does not waive
    /// (the broker's check, again for the routes that skip it). `--no-verdict` keeps it.
    fn gate_secrets(&self, base: &str, oid: &str) -> Result<(), Stop> {
        let git = || {
            let mut c = Command::new("git");
            c.current_dir(&self.repo);
            c
        };
        let range = [oid, "--not", &format!("origin/{base}")];
        secrets::check_range(&git, &range, &SecretsConfig::of_host()).map_err(|refusal| {
            self.pr_event("secrets", oid, json!({"ok": false, "findings": refusal.findings()}));
            Stop::Refuse(refusal.to_string())
        })
    }

    /// ADR-033 decision 6: the review of this PR must be `approved` or `skipped` for the
    /// fetched head, judged against the PR's base branch. Fails closed: an unreadable log is a
    /// missing verdict.
    fn gate_verdict(&self, oid: &str, base: &str) -> Result<(), Stop> {
        let found = self.recorded_verdict(oid, base);
        let allowed = merge_allowed(&found, self.pr, oid);
        self.pr_event("verdict", oid, json!({"ok": allowed.is_ok(), "state": format!("{found:?}")}));
        allowed.map_err(|why| {
            // Another review of the same head must not answer the reviewer's "simplify?".
            let next = if matches!(found, PrVerdict::Current(Verdict::Simplify)) {
                "the design is the maintainer's decision, take it to them; only on their order".to_string()
            } else {
                format!("review it with `cdamux run --mode review --repo {} --pr {}`, or, on the maintainer's order,", self.repo.display(), self.pr)
            };
            Stop::Refuse(format!("{why}; {next} merge with --no-verdict \"<reason>\""))
        })
    }

    fn recorded_verdict(&self, oid: &str, base: &str) -> PrVerdict {
        let events = crate::log::log_dir().map(|d| crate::log::read_since(&d, 0)).unwrap_or_default();
        pr_verdict(&events, &self.repo.display().to_string(), self.pr, oid, base)
    }

    /// `--no-verdict`: a human decision, logged before the merge goes on. No log, no override.
    fn override_verdict(&self, oid: &str, reason: &str) -> Result<(), Stop> {
        let data = json!({"decision": "merge.no-verdict", "from": "human", "pr": self.pr, "head": oid, "reason": reason,
            "text": format!("merge PR #{} without a review verdict: {reason}", self.pr)});
        let mut ev = NewEvent::new("human", data).client("cdamux-merge");
        ev.repo = Some(self.repo.display().to_string());
        if let Some(agent) = std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()) {
            ev = ev.actor_agent(&agent);
        }
        crate::log::append(ev).map(drop).map_err(|e| Stop::Refuse(format!("cannot log the --no-verdict override: {e}")))
    }

    /// `orch_pr_mergeable`: GitHub computes it lazily, so UNKNOWN is re-asked until
    /// `ORCH_MERGEABLE_WAIT`. `(state, true)` only for an OPEN, MERGEABLE PR.
    fn mergeable(&self) -> Result<(String, bool), Stop> {
        let n = self.pr.to_string();
        let start = Instant::now();
        loop {
            let v = self.gh(&["pr", "view", &n, "--json", "mergeable,state"]);
            if !v.ok {
                return Ok(("UNKNOWN".into(), false));
            }
            let j: Value = serde_json::from_str(&v.stdout).unwrap_or(Value::Null);
            let m = j["mergeable"].as_str().filter(|m| !m.is_empty()).unwrap_or("UNKNOWN").to_string();
            let open = j["state"].as_str().is_none_or(|s| s.is_empty() || s == "OPEN");
            if m == "UNKNOWN" && start.elapsed() < self.env.mergeable_wait {
                nap(self.env.mergeable_poll)?;
                continue;
            }
            return Ok((m.clone(), open && m == "MERGEABLE"));
        }
    }

    fn grace_over(&self, elapsed: Duration) -> bool {
        elapsed >= self.env.ci_no_checks_grace || elapsed >= self.env.ci_timeout
    }

    /// One reading of the checks, without a CI wait. Only where no checks would count as green
    /// is "no checks reported" asked again, for the whole grace period, once per `Merger`
    /// (`board reconcile` reads before it merges, both under the lock).
    pub(crate) fn checks_now(&self) -> Result<Checks, Stop> {
        let n = self.pr.to_string();
        let start = Instant::now();
        loop {
            let v = self.gh(&["pr", "checks", &n, "--json", "name,state,bucket"]);
            let none = no_checks_reported(v.ok, &v.stdout, &v.stderr);
            if none && self.env.allow_no_checks && !self.grace_spent.get() {
                if start.elapsed() < self.env.ci_no_checks_grace {
                    nap(self.env.ci_poll)?;
                    continue;
                }
                self.grace_spent.set(true);
            }
            let json = if none { "[]" } else { v.stdout.trim() };
            return Ok(classify_checks(json, self.env.allow_no_checks));
        }
    }

    /// `orch_pr_checks_watch`: green | red | none | timeout (a timeout is not a red CI).
    fn checks_watch(&self) -> Result<Checks, Stop> {
        let n = self.pr.to_string();
        let start = Instant::now();
        loop {
            let v = self.gh(&["pr", "checks", &n, "--json", "name,state,bucket"]);
            let elapsed = start.elapsed();
            let json = if no_checks_reported(v.ok, &v.stdout, &v.stderr) && self.grace_over(elapsed) {
                "[]".to_string()
            } else {
                v.stdout.trim().to_string()
            };
            let st = if json.is_empty() { Checks::Pending } else { classify_checks(&json, self.env.allow_no_checks) };
            match st {
                Checks::Green | Checks::Red => return Ok(st),
                Checks::None => {
                    eprintln!("orch: PR #{n} has no checks; set ORCH_ALLOW_NO_CHECKS=1 or add CI (see doc/configuration.md)");
                    return Ok(st);
                }
                Checks::Pending if elapsed >= self.env.ci_timeout => {
                    return Err(Stop::Refuse("timeout".into()));
                }
                Checks::Pending => nap(self.env.ci_poll)?,
            }
        }
    }

    /// Rebase the PR head on `origin/<base>` in a temp worktree, publish it with a lease and
    /// wait for CI on the new head. Returns the new head sha.
    fn rebase_publish(&self, head: &str, base: &str, old: &str) -> Result<String, Stop> {
        let n = self.pr.to_string();
        let cross = self.gh(&["pr", "view", &n, "--json", "isCrossRepository", "-q", ".isCrossRepository"]);
        if cross.line() == "true" {
            return refuse(format!("behind origin/{base} and the PR comes from a fork: no write access, the author rebases"));
        }
        let orch = self.repo.join(".orch");
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let path = orch.join(format!("merge-rebase.{}{nanos}", std::process::id()));
        if fs::create_dir_all(&orch).and_then(|()| fs::create_dir(&path)).is_err() {
            return refuse("cannot create a temp worktree");
        }
        let wt = TempWt { repo: self.repo.clone(), path };
        eprintln!("merge-lock: PR #{n} is behind origin/{base}; rebasing in {}", wt.path.display());
        self.rebase_in(&wt.path, head, base, old)
    }

    fn rebase_in(&self, wt: &Path, head: &str, base: &str, old: &str) -> Result<String, Stop> {
        let wts = wt.display().to_string();
        if !self.git(&["worktree", "add", "-q", "--detach", &wts, old]).ok {
            return refuse(format!("cannot add a worktree on {head}"));
        }
        let rebased = run_in(wt, "git", &["rebase", "-q", &format!("origin/{base}")]);
        if !rebased.ok {
            let conflict = !run_in(wt, "git", &["diff", "--name-only", "--diff-filter=U"]).line().is_empty();
            let _ = run_in(wt, "git", &["rebase", "--abort"]);
            return refuse(if conflict {
                format!("behind origin/{base} and the rebase conflicts: the worker rebases by hand")
            } else {
                format!("rebase on origin/{base} failed (not a conflict): {}", rebased.stderr.lines().last().unwrap_or("").trim())
            });
        }
        check_signal()?;
        let diff = run_in(wt, "git", &["diff", "--name-only", "--no-renames", &format!("origin/{base}"), "HEAD"]);
        // A meta merge (ADR-016) of a repo that declares a gate command (`verify-gate`, else
        // `verify:`) re-verifies with it: the meta paths are all docs, so the docs skip would
        // never let it run.
        let level = match self.opts.paths {
            Paths::Foam if verify::command_declared(&|f| self.base_file(base, f), Level::Gate) => Level::Gate,
            _ => Level::Slice,
        };
        if level == Level::Slice && docs_only(&diff.stdout) {
            eprintln!("merge-lock: docs-only diff, verify skipped");
            if self.opts.paths == Paths::Foam {
                // A meta merge verifies only a declared command: say how to declare one.
                eprintln!("merge-lock: no gate verify declared on origin/{base}; to verify meta merges add `verify: <command>` to AGENTS.md on {base}");
            }
        } else {
            self.rebase_verify(wt, base, level)?;
        }
        let new = run_in(wt, "git", &["rev-parse", "HEAD"]);
        if !new.ok {
            return refuse("cannot read the rebased head");
        }
        let new = new.line().to_string();
        let lease = format!("--force-with-lease=refs/heads/{head}:{old}");
        let pushed = run_in(wt, "git", &["push", "-q", &lease, "origin", &format!("HEAD:refs/heads/{head}")]);
        if !pushed.ok {
            return refuse(format!("the leased update of {head} failed (head moved, or no write access)"));
        }
        // A clean rebase of this command keeps the review. Recorded before the CI watch, so a
        // timeout there does not leave the new head unreviewed.
        if let PrVerdict::Current(v @ (Verdict::Approved | Verdict::Skipped)) = self.recorded_verdict(old, base) {
            record_verdict(&self.repo, self.pr, v, (&new, base),&format!("carried over from {old} by the rebase of cdamux merge"), "cdamux-merge");
        }
        // GitHub lags on headRefOid after a push: poll for the pushed sha. The bound starts
        // here, not before the rebase + verify (a long verify would eat all of it). A third
        // sha is the author pushing meanwhile; it keeps the same refusal.
        let waited = wait_head(&new, old, self.env.rebase_wait, self.env.rebase_poll, || read_head(&self.repo, self.pr), nap)?;
        if waited != HeadWait::Reached {
            return refuse(format!("GitHub still shows head {}, not the rebased {new}", waited.seen()));
        }
        // The push re-triggers CI: merge only on green (or none with allow-no-checks).
        let st = match self.checks_watch() {
            Ok(st) => st,
            Err(Stop::Refuse(r)) => {
                return refuse(format!("checks {r} on the rebased head {new}"));
            }
            Err(e) => return Err(e),
        };
        self.pr_event("checks", &new, json!({"state": st.as_str()}));
        if st != Checks::Green {
            return refuse(format!("checks {} on the rebased head {new}", st.as_str()));
        }
        Ok(new)
    }

    /// Verify of the rebased tree: `ORCH_MERGE_REBASE_VERIFY` (`none`|`0` skips), else the
    /// command `origin/<base>` declares for `level`, so the PR cannot change what judges it.
    /// Output goes to a log of this PR, its tail is shown on failure. Each way out names its
    /// cause: failed, time limit, no command declared, or not runnable.
    fn rebase_verify(&self, wt: &Path, base: &str, level: Level) -> Result<(), Stop> {
        let mut env = VerifyEnv::from_env();
        let operator = self.env.rebase_verify.as_str();
        let found = match operator {
            "none" | "0" => return Ok(()),
            "" => self.declared_verify(base, level, &env)?,
            cmd => {
                env.untrusted = false;
                Resolved { cmd: cmd.to_string(), source: "env:ORCH_MERGE_REBASE_VERIFY".to_string() }
            }
        };
        let cmd = found.cmd.replace('\n', "; ");
        eprintln!("merge-lock: verify ({}, base origin/{base}): {cmd}", found.source);
        let log = self.repo.join(format!(".orch/merge-verify-pr{}.log", self.pr));
        let _ = fs::remove_file(&log);
        let stop = || SIGNAL.load(Ordering::SeqCst) != 0;
        let limit = verify::Limit { time: self.env.verify_timeout, stop: &stop };
        let ran = verify::run_resolved(wt, level, found, &env, &log, operator.is_empty(), Some(&limit));
        check_signal()?;
        // Only a log that this run wrote is named.
        let log_note = if log.is_file() { format!(", log: {}", log.display()) } else { String::new() };
        if !matches!(&ran, Ok(r) if r.rc == 0 && !r.timed_out) {
            let text = fs::read(&log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            eprintln!("{}", lines[lines.len().saturating_sub(20)..].join("\n"));
        }
        match ran {
            Ok(r) if r.timed_out => refuse(format!(
                "verify time limit reached after rebase on origin/{base} ({}s, ORCH_MERGE_VERIFY_TIMEOUT; command `{cmd}`{log_note})",
                self.env.verify_timeout.as_secs_f64()
            )),
            Ok(r) if r.rc != 0 => refuse(format!("verify failed after rebase on origin/{base} (exit {}, command `{cmd}`{log_note})", r.rc)),
            Ok(_) => Ok(()),
            Err(e) => refuse(format!("verify could not run after rebase on origin/{base}: {e}{log_note}")),
        }
    }

    /// The command `origin/<base>` declares. A command only detected from its files still runs
    /// for one release, with a warning (PLAN-factory-throughput slice 1.1).
    fn declared_verify(&self, base: &str, level: Level, env: &VerifyEnv) -> Result<Resolved, Stop> {
        let file = |f: &str| self.base_file(base, f);
        let has = |f: &str| self.base_entry(base, f).is_some();
        let Ok(found) = verify::resolve_with(&file, &has, level, env, false) else {
            return refuse(format!(
                "no verify command declared on origin/{base}: add the line `verify: <your test command>` to AGENTS.md on {base}"
            ));
        };
        if found.source == "heuristic" {
            eprintln!(
                "merge-lock: warning: no verify command declared on origin/{base}, detected one from its files. The next release refuses this merge: add this line to AGENTS.md on {base}:\nverify: {}",
                found.cmd
            );
        }
        Ok(found)
    }

    /// Git mode of `path` on `origin/<base>`, `None` when it is not there.
    fn base_entry(&self, base: &str, path: &str) -> Option<String> {
        let entry = self.git(&["ls-tree", &format!("origin/{base}"), "--", path]);
        entry.stdout.split_whitespace().next().map(str::to_string)
    }

    /// Text of `path` on `origin/<base>`, through symlinks (`AGENTS.md` -> `CLAUDE.md`). `None`
    /// for a loop or an absolute target, which the base branch does not hold.
    fn base_file(&self, base: &str, path: &str) -> Option<String> {
        let mut path = path.to_string();
        for _ in 0..8 {
            let mode = self.base_entry(base, &path)?;
            let out = self.git(&["cat-file", "blob", &format!("origin/{base}:{path}")]);
            if !out.ok || mode != "120000" {
                return out.ok.then_some(out.stdout);
            }
            if out.stdout.starts_with('/') {
                return None;
            }
            path = link_target(&path, &out.stdout);
        }
        None
    }
}

/// Repo path a symlink at `path` with the content `target` points to.
fn link_target(path: &str, target: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

// --- reconcile (`orch_board_reconcile`) --------------------------------------------------

/// Board truth (ADR-016 §3b): cards whose PR merged move to done through one foam-only PR
/// (`board_reconcile`, which takes the merge lock this caller has released). Never fails the
/// merge. Off with `ORCH_BOARD_RECONCILE=0` or without `foam/board`.
fn board_reconcile(repo: &Path) {
    if std::env::var("ORCH_BOARD_RECONCILE").is_ok_and(|v| v == "0") || !repo.join("foam/board").is_dir() {
        return;
    }
    match crate::board_reconcile::run(repo, crate::board_reconcile::Mode::Pr, true) {
        // Diagnostics here: stdout stays the merge result.
        Ok(lines) => lines.iter().for_each(|l| eprintln!("{l}")),
        Err(e) => eprintln!("orch: board reconcile failed ({e}); run `cdamux board reconcile --pr` in {}", repo.display()),
    }
}

// --- entry points ------------------------------------------------------------------------

pub(crate) fn take_lock(repo: &Path) -> Result<lock::Lock, u8> {
    let run = std::env::var("ORCH_RUN_ID").unwrap_or_default();
    let stop = || SIGNAL.load(Ordering::SeqCst) != 0;
    lock::acquire_merge_until(repo, &run, lock::merge_wait_from_env(), &stop).map_err(|e| {
        if let Err(Stop::Signal(sig)) = check_signal() {
            return u8::try_from(128 + sig).unwrap_or(EXIT_REFUSED);
        }
        if !matches!(e, LockError::MergeTimeout { .. }) {
            eprintln!("merge-lock: {e}");
            return EXIT_REFUSED;
        }
        eprintln!("merge-lock: {}/.orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)", repo.display());
        EXIT_LOCK_HELD
    })
}

/// `cdamux merge PR`: exit code of the whole command.
pub fn run_merge(dir: &Path, pr: u64, opts: Opts) -> u8 {
    let _signals = SignalFlag::install();
    let m = Merger::new(dir, pr, opts);
    let mut lock = match take_lock(m.repo()) {
        Ok(l) => l,
        Err(code) => return code,
    };
    let res = m.merge();
    // Released before the reconcile: that foam-only PR takes this same lock.
    lock.release();
    match res {
        Ok(_) => {
            board_reconcile(m.repo());
            0
        }
        Err(Stop::Refuse(why)) => {
            eprintln!("merge-lock: PR #{pr} not merged: {why}");
            EXIT_REFUSED
        }
        Err(Stop::Signal(sig)) => u8::try_from(128 + sig).unwrap_or(EXIT_REFUSED),
    }
}

/// `cdamux merge -- CMD...`: run CMD in the repo root under the merge lock; its status.
pub fn run_locked(dir: &Path, cmd: &[String]) -> u8 {
    let repo = repo_root(dir);
    let Some((prog, args)) = cmd.split_first() else { return EXIT_USAGE };
    let _lock = match take_lock(&repo) {
        Ok(l) => l,
        Err(code) => return code,
    };
    match Command::new(prog).args(args).current_dir(&repo).status() {
        Ok(st) => {
            use std::os::unix::process::ExitStatusExt;
            u8::try_from(st.code().unwrap_or_else(|| 128 + st.signal().unwrap_or(0))).unwrap_or(EXIT_REFUSED)
        }
        Err(e) => {
            eprintln!("merge-lock: {prog}: {e}");
            if e.kind() == std::io::ErrorKind::NotFound { 127 } else { 126 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_matches_the_adr_016_prefixes() {
        for ok in ["prd/PRD-403.md", "plans/PLAN-406.md", "foam/decisions/ADR-016.md", "foam/board/406.md", "foam/index.md", "foam/architecture/notes.md", "./foam/board/1.md"] {
            assert!(path_allowed(ok), "{ok}");
        }
        for no in ["doc/orchestration.md", "README.md", "skills/core/cda-dev/SKILL.md", "foam/features/shipped.md", "foam/features/index.md", "foam/features", "foam/out-of-scope.md", "./foam/out-of-scope.md", "cdamux/crates/cdamux-cli/src/main.rs", "install.sh", "foamy/x.md", "prdx/x.md", ""] {
            assert!(!path_allowed(no), "{no}");
        }
        assert!(paths_allowlisted(&["prd/x.md", "foam/board/c.md"]));
        assert!(!paths_allowlisted(&["prd/x.md", "skills/x.sh"]), "mixed list fails closed");
        assert!(!paths_allowlisted::<&str>(&[]), "empty list fails closed");
    }

    #[test]
    fn checks_classify_like_lib_ci() {
        let c = |j: &str, allow| classify_checks(j, allow);
        assert_eq!(c("[]", false), Checks::None);
        assert_eq!(c("[]", true), Checks::Green);
        assert_eq!(c(r#"[{"state":"SUCCESS","bucket":"pass"}]"#, false), Checks::Green);
        assert_eq!(c(r#"[{"state":"FAILURE","bucket":"fail"},{"state":"PENDING","bucket":"pending"}]"#, false), Checks::Red);
        assert_eq!(c(r#"[{"state":"QUEUED","bucket":"pending"}]"#, false), Checks::Pending);
        assert_eq!(c("not json", false), Checks::Pending);
        // Skipped and neutral runs (`skipping`) block nothing and hide nothing.
        let with = |other: &str| c(&format!(r#"[{{"state":"SKIPPED","bucket":"skipping"}},{other}]"#), false);
        assert_eq!(with(r#"{"state":"NEUTRAL","bucket":"skipping"}"#), Checks::Green);
        assert_eq!(with(r#"{"state":"FAILURE","bucket":"fail"}"#), Checks::Red);
        assert_eq!(with(r#"{"state":"QUEUED","bucket":"pending"}"#), Checks::Pending);
        assert_eq!(with(r#"{"state":"CANCELLED","bucket":"cancel"}"#), Checks::Pending);
    }

    #[test]
    fn agents_flag_is_a_line_start_word() {
        let d = tempfile::tempdir().unwrap();
        let w = |s: &str| fs::write(d.path().join("AGENTS.md"), s).unwrap();
        assert!(!agents_allow_no_checks(d.path()));
        w("x\n  orch: allow-no-checks\n");
        assert!(agents_allow_no_checks(d.path()));
        w("see orch: allow-no-checks\n");
        assert!(!agents_allow_no_checks(d.path()));
        w("orch: allow-no-checksx\n"); // grep's \b: a word character after the flag does not match
        assert!(!agents_allow_no_checks(d.path()));
    }

    #[test]
    fn docs_only_paths() {
        assert!(docs_only("doc/a.md\nfoam/x\nREADME.md\n"));
        assert!(!docs_only("doc/a.md\nsrc/a.rs\n"));
    }
}

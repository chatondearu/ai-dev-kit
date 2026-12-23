//! `cdamux pr watch` (PLAN-681 slice 5, #754): the CI watch, mergeable poll and PR-state
//! poll of the former bash harness (`orch_pr_checks_watch`, `orch_pr_mergeable`,
//! `orch_pr_state`), with the same env names and timings, each transition appended as a `pr` event with an
//! idempotency key (fail-open: a failed append never stops the watch). A PR merged by the
//! maintainer during the watch ends it as done.
//!
//! [`wait_head`] is the shared `headRefOid` poll (GitHub lags after a push). It takes the
//! head reader and the sleep as closures so `cdamux merge` (#757) can call it with its own
//! signal-aware sleep in place of the inline copy of the rebase path.

use crate::log::{emit, NewEvent};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Knobs of the watch, read once from the environment.
#[derive(Clone, Debug)]
pub struct WatchEnv {
    /// `ORCH_CI_TIMEOUT`: bound of the CI watch.
    pub timeout: Duration,
    /// `ORCH_CI_POLL`: pause between two `gh pr checks`.
    pub poll: Duration,
    /// `ORCH_CI_NO_CHECKS_GRACE` (bash: `_ORCH_CI_NO_CHECKS_GRACE`): how long "no checks
    /// reported" stays pending so a fresh push can register its checks.
    pub grace: Duration,
    /// `ORCH_MERGEABLE_WAIT`: how long UNKNOWN is re-asked.
    pub mergeable_wait: Duration,
    /// `ORCH_MERGEABLE_POLL`.
    pub mergeable_poll: Duration,
    /// `ORCH_ALLOW_NO_CHECKS=1` or `orch: allow-no-checks` in the checkout's AGENTS.md.
    pub allow_no_checks: bool,
}

fn var(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn secs(k: &str, d: f64) -> Duration {
    Duration::from_secs_f64(var(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 0.0).unwrap_or(d))
}

impl WatchEnv {
    pub fn read(repo: &Path) -> Self {
        Self {
            timeout: secs("ORCH_CI_TIMEOUT", 1800.0),
            poll: secs("ORCH_CI_POLL", 5.0),
            grace: var("ORCH_CI_NO_CHECKS_GRACE")
                .map(|_| secs("ORCH_CI_NO_CHECKS_GRACE", 60.0))
                .unwrap_or_else(|| secs("_ORCH_CI_NO_CHECKS_GRACE", 60.0)),
            mergeable_wait: secs("ORCH_MERGEABLE_WAIT", 60.0),
            mergeable_poll: secs("ORCH_MERGEABLE_POLL", 5.0),
            allow_no_checks: var("ORCH_ALLOW_NO_CHECKS").as_deref() == Some("1") || agents_allow_no_checks(repo),
        }
    }
}

/// `orch: allow-no-checks` in the checkout's AGENTS.md (`orch_apply_agents_orch_flags`),
/// never read from a PR tree.
fn agents_allow_no_checks(repo: &Path) -> bool {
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

// --- the head poll ---------------------------------------------------------------------

/// How the wait for the pushed head ended.
#[derive(Debug, PartialEq, Eq)]
pub enum HeadWait {
    /// GitHub shows the pushed sha.
    Reached,
    /// GitHub shows a sha that is neither the old nor the pushed one: the author pushed
    /// meanwhile.
    Third(String),
    /// Still the old sha (or unreadable, `""`) at the bound.
    Timeout(String),
}

impl HeadWait {
    /// The sha GitHub showed last, `unknown` when it was unreadable.
    pub fn seen(&self) -> &str {
        match self {
            HeadWait::Third(s) | HeadWait::Timeout(s) if !s.is_empty() => s,
            _ => "unknown",
        }
    }
}

/// `ORCH_MERGE_REBASE_WAIT` (60 s) and `ORCH_MERGE_REBASE_POLL` (1 s).
pub fn head_poll_env() -> (Duration, Duration) {
    (secs("ORCH_MERGE_REBASE_WAIT", 60.0), secs("ORCH_MERGE_REBASE_POLL", 1.0))
}

/// Poll `head` until it returns `new`, the sha a leased push just published over `old`.
/// The bound `wait` starts at the call: call it right after the push, not before a long
/// rebase or verify. A third sha ends the wait at once. `nap` sleeps one poll and may
/// abort the wait with its own error (a caught signal).
pub fn wait_head<E>(
    new: &str,
    old: &str,
    wait: Duration,
    poll: Duration,
    mut head: impl FnMut() -> String,
    mut nap: impl FnMut(Duration) -> Result<(), E>,
) -> Result<HeadWait, E> {
    let start = Instant::now();
    loop {
        let cur = head();
        if cur == new {
            return Ok(HeadWait::Reached);
        }
        if !cur.is_empty() && cur != old {
            return Ok(HeadWait::Third(cur));
        }
        if start.elapsed() >= wait {
            return Ok(HeadWait::Timeout(cur));
        }
        nap(poll)?;
    }
}

/// `headRefOid` of the PR as GitHub shows it now; empty when unreadable.
pub fn read_head(repo: &Path, pr: u64) -> String {
    let n = pr.to_string();
    let out = gh(repo, &["pr", "view", &n, "--json", "headRefOid", "-q", ".headRefOid"]);
    if out.ok { out.stdout.trim().to_string() } else { String::new() }
}

// --- the watch -------------------------------------------------------------------------

/// How the CI watch ended (`orch_pr_checks_watch`); a timeout is not a red CI.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Ci {
    Green,
    Red,
    None,
    Timeout,
}

impl Ci {
    pub fn as_str(self) -> &'static str {
        match self {
            Ci::Green => "green",
            Ci::Red => "red",
            Ci::None => "none",
            Ci::Timeout => "timeout",
        }
    }
}

/// How the watch ended.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Outcome {
    /// CI settled; `mergeable` is the answer of the mergeable poll, only asked on green.
    Ci { ci: Ci, mergeable: Option<String> },
    /// The maintainer merged the PR during the watch: done.
    Merged,
    /// The PR was closed without a merge.
    Closed,
}

impl Outcome {
    /// Done: merged by the maintainer, or green CI on an OPEN, MERGEABLE PR.
    pub fn is_done(&self) -> bool {
        match self {
            Outcome::Merged => true,
            Outcome::Ci { ci: Ci::Green, mergeable } => mergeable.as_deref() == Some("MERGEABLE"),
            _ => false,
        }
    }

    /// The one word printed on stdout.
    pub fn word(&self) -> &'static str {
        match self {
            Outcome::Ci { ci, .. } => ci.as_str(),
            Outcome::Merged => "merged",
            Outcome::Closed => "closed",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Poll {
    Green,
    Red,
    None,
    Pending,
}

impl Poll {
    fn as_str(self) -> &'static str {
        match self {
            Poll::Green => "green",
            Poll::Red => "red",
            Poll::None => "none",
            Poll::Pending => "pending",
        }
    }
}

/// `_orch_pr_checks_classify` on the JSON of `gh pr checks --json name,state,bucket`.
fn classify(json: &str, allow_none: bool) -> Poll {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return Poll::Pending };
    if items.is_empty() {
        return if allow_none { Poll::Green } else { Poll::None };
    }
    let field = |i: &Value, k: &str| i[k].as_str().unwrap_or("").to_string();
    if items.iter().any(|i| field(i, "bucket") == "fail" || field(i, "state") == "FAILURE") {
        return Poll::Red;
    }
    let pending = |i: &Value| {
        field(i, "bucket") == "pending" || ["PENDING", "IN_PROGRESS", "QUEUED"].contains(&field(i, "state").as_str())
    };
    if items.iter().any(pending) {
        return Poll::Pending;
    }
    if items.iter().all(|i| field(i, "bucket") == "pass") { Poll::Green } else { Poll::Pending }
}

struct Out {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Every gh call runs in the repo with `GH_REPO` cleared, so gh never resolves another repo.
fn gh(dir: &Path, args: &[&str]) -> Out {
    let out = Command::new("gh")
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
        Err(e) => Out { ok: false, stdout: String::new(), stderr: format!("gh: {e}") },
    }
}

/// `state` (OPEN|MERGED|CLOSED) and `headRefOid` of the PR; `None` when the lookup failed,
/// which is never "merged" (L11).
fn pr_view(repo: &Path, pr: u64) -> Option<(String, String)> {
    let out = gh(repo, &["pr", "view", &pr.to_string(), "--json", "state,headRefOid"]);
    if !out.ok {
        return None;
    }
    let j: Value = serde_json::from_str(&out.stdout).ok()?;
    let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
    Some((s("state"), s("headRefOid")))
}

pub struct Watcher<'a> {
    repo: &'a Path,
    pr: u64,
    env: WatchEnv,
}

impl<'a> Watcher<'a> {
    pub fn new(repo: &'a Path, pr: u64, env: WatchEnv) -> Self {
        Self { repo, pr, env }
    }

    /// One `pr` event per transition. The key names the repo, PR, head and new state, so a
    /// re-run of the same watch never appends twice.
    fn event(&self, action: &str, head: &str, key: &str, extra: Value) {
        let mut data = json!({"action": action, "number": self.pr, "head": head});
        if let (Some(d), Some(e)) = (data.as_object_mut(), extra.as_object()) {
            d.extend(e.clone());
        }
        let mut ev = NewEvent::new("pr", data);
        ev.run = var("ORCH_RUN_ID");
        ev.repo = Some(self.repo.display().to_string());
        let idem = format!("pr.{action}:{}#{}:{head}:{key}", self.repo.display(), self.pr);
        emit(ev.idem(idem).client("cdamux-pr"));
    }

    /// Watch CI to a verdict, then (on green) the mergeable state. Ends early when the PR
    /// is merged (done) or closed.
    pub fn watch(&self) -> Outcome {
        let n = self.pr.to_string();
        let start = Instant::now();
        let mut last: Option<Poll> = None;
        let mut head = String::new();
        loop {
            if let Some((state, h)) = pr_view(self.repo, self.pr) {
                if !h.is_empty() {
                    head = h;
                }
                if let Some(end) = self.ended(&state, &head) {
                    return end;
                }
            }
            let v = gh(self.repo, &["pr", "checks", &n, "--json", "name,state,bucket"]);
            let elapsed = start.elapsed();
            // Real gh on a PR without checks: empty stdout, exit 1, "no checks reported".
            let json = if !v.ok && v.stdout.trim().is_empty() && v.stderr.contains("no checks reported")
                && (elapsed >= self.env.grace || elapsed >= self.env.timeout)
            {
                "[]".to_string()
            } else {
                v.stdout.trim().to_string()
            };
            let st = if json.is_empty() { Poll::Pending } else { classify(&json, self.env.allow_no_checks) };
            if last != Some(st) {
                self.event("checks", &head, st.as_str(), json!({"state": st.as_str()}));
                last = Some(st);
            }
            let ci = match st {
                Poll::Green => Ci::Green,
                Poll::Red => Ci::Red,
                Poll::None => {
                    eprintln!("orch: PR #{n} has no checks; set ORCH_ALLOW_NO_CHECKS=1 or add CI (see doc/configuration.md)");
                    Ci::None
                }
                Poll::Pending if elapsed >= self.env.timeout => Ci::Timeout,
                Poll::Pending => {
                    std::thread::sleep(self.env.poll);
                    continue;
                }
            };
            if ci != Ci::Green {
                if ci == Ci::Timeout {
                    self.event("checks", &head, "timeout", json!({"state": "timeout"}));
                }
                return Outcome::Ci { ci, mergeable: None };
            }
            return self.mergeable(&head);
        }
    }

    /// The PR state ends the watch when it is MERGED (done) or CLOSED.
    fn ended(&self, state: &str, head: &str) -> Option<Outcome> {
        let end = match state {
            "MERGED" => Outcome::Merged,
            "CLOSED" => Outcome::Closed,
            _ => return None,
        };
        self.event("state", head, state, json!({"state": state}));
        Some(end)
    }

    /// `orch_pr_mergeable`: GitHub computes it lazily, so UNKNOWN is re-asked until
    /// `ORCH_MERGEABLE_WAIT`, then refused.
    fn mergeable(&self, head: &str) -> Outcome {
        let n = self.pr.to_string();
        let start = Instant::now();
        let mut m;
        loop {
            let v = gh(self.repo, &["pr", "view", &n, "--json", "mergeable,state"]);
            let j: Value = if v.ok { serde_json::from_str(&v.stdout).unwrap_or(Value::Null) } else { Value::Null };
            let state = j["state"].as_str().unwrap_or("");
            if let Some(end) = self.ended(state, head) {
                return end;
            }
            m = j["mergeable"].as_str().filter(|m| !m.is_empty()).unwrap_or("UNKNOWN").to_string();
            if !v.ok || m != "UNKNOWN" || start.elapsed() >= self.env.mergeable_wait {
                break;
            }
            std::thread::sleep(self.env.mergeable_poll);
        }
        self.event("mergeable", head, &m, json!({"mergeable": m}));
        Outcome::Ci { ci: Ci::Green, mergeable: Some(m) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const MS: Duration = Duration::from_millis(1);

    fn run(heads: &[&str], wait: Duration) -> (HeadWait, usize) {
        let calls = Cell::new(0);
        let naps = Cell::new(0);
        let got = wait_head::<()>(
            "new",
            "old",
            wait,
            MS,
            || {
                // The last answer repeats, as GitHub does once it settles.
                let i = calls.get().min(heads.len() - 1);
                calls.set(calls.get() + 1);
                heads[i].to_string()
            },
            |_| {
                naps.set(naps.get() + 1);
                std::thread::sleep(MS);
                Ok(())
            },
        )
        .unwrap();
        (got, naps.get())
    }

    #[test]
    fn head_poll_waits_for_the_pushed_sha() {
        let (got, naps) = run(&["old", "old", "", "new"], Duration::from_secs(5));
        assert_eq!(got, HeadWait::Reached);
        assert_eq!(naps, 3, "one nap per stale or unreadable answer");
    }

    #[test]
    fn head_poll_refuses_a_third_sha_at_once() {
        let (got, naps) = run(&["old", "other", "new"], Duration::from_secs(5));
        assert_eq!(got, HeadWait::Third("other".into()));
        assert_eq!(got.seen(), "other");
        assert_eq!(naps, 1);
    }

    #[test]
    fn head_poll_refuses_on_timeout() {
        let (got, _) = run(&["old"], Duration::from_millis(20));
        assert_eq!(got, HeadWait::Timeout("old".into()));
        let (got, _) = run(&[""], Duration::from_millis(20));
        assert_eq!(got.seen(), "unknown");
    }

    #[test]
    fn head_poll_nap_error_aborts_the_wait() {
        let got = wait_head("new", "old", Duration::from_secs(5), MS, || "old".into(), |_| Err("signal"));
        assert_eq!(got, Err("signal"));
    }

    #[test]
    fn classify_follows_the_bash_table() {
        let c = |j: &str| classify(j, false);
        assert_eq!(c(r#"[{"state":"SUCCESS","bucket":"pass"}]"#), Poll::Green);
        assert_eq!(c(r#"[{"state":"SUCCESS","bucket":"pass"},{"state":"FAILURE","bucket":"fail"}]"#), Poll::Red);
        assert_eq!(c(r#"[{"state":"SUCCESS","bucket":"pass"},{"state":"QUEUED","bucket":"pending"}]"#), Poll::Pending);
        assert_eq!(c(r#"[{"state":"SKIPPED","bucket":"skipping"}]"#), Poll::Pending);
        assert_eq!(c("[]"), Poll::None);
        assert_eq!(classify("[]", true), Poll::Green);
        assert_eq!(c("not json"), Poll::Pending);
    }
}

//! `cdamux run --mode review --pr N` (ADR-033, amended for #1038): the review gate of
//! `cdamux run` on a PR that no run opened. A fresh reviewer that reads a throwaway worktree of
//! the head and runs nothing, or `skipped` for a small low-risk diff; no fix hop. It records the
//! `review.verdict` that `cdamux merge` reads and never pushes, comments or merges. No code of
//! the PR runs here: verify and CI are the merge command's job.

use crate::merge::{repo_root, run_in};
use crate::pr_watch::read_head;
use crate::run_issue_host::RunHost;
use crate::run_review::{classify, gate, parse_numstat, ReviewConfig, ReviewCtx};
use crate::run_ship::Ship;
use serde_json::Value;
use std::path::Path;

/// What to print and the exit code: 0 approved or skipped, 1 otherwise, 2 refused before any
/// review (nothing recorded).
#[derive(Debug, PartialEq, Eq)]
pub struct Reviewed {
    pub rc: u8,
    pub message: String,
}

pub fn run(dir: &Path, pr: u64, agent: Option<&str>, run_id: &str) -> Reviewed {
    review(dir, pr, agent, run_id).unwrap_or_else(|message| Reviewed { rc: 2, message: format!("review: {message}") })
}

fn review(dir: &Path, pr: u64, agent: Option<&str>, run_id: &str) -> Result<Reviewed, String> {
    let repo = repo_root(dir);
    let view = run_in(&repo, "gh", &["pr", "view", &pr.to_string(), "--json", "headRefName,baseRefName,isCrossRepository,state,title"]);
    let meta: Value = serde_json::from_str(&view.stdout).ok().filter(|_| view.ok).ok_or_else(|| format!("cannot read PR #{pr} (gh)"))?;
    let text = |k: &str| meta[k].as_str().unwrap_or("").to_string();
    let (head_ref, base) = (text("headRefName"), text("baseRefName"));
    if meta["isCrossRepository"] != Value::Bool(false) {
        // A stranger's change is the maintainer's to review.
        return Err(format!("PR #{pr} comes from a fork"));
    }
    if text("state") != "OPEN" {
        return Err(format!("PR #{pr} is not open"));
    }
    if head_ref.is_empty() || base.is_empty() {
        return Err("PR metadata unreadable".into());
    }
    if !run_in(&repo, "git", &["fetch", "-q", "origin", &base, &head_ref]).ok {
        return Err(format!("git fetch origin {base} {head_ref} failed"));
    }
    // Read before the review: the verdict names this commit.
    let sha = read_head(&repo, pr);
    let range = format!("origin/{base}...{sha}");
    let diff = run_in(&repo, "git", &["diff", "--numstat", "--no-renames", &range]);
    if sha.is_empty() || !diff.ok {
        return Err(format!("cannot read the diff of PR #{pr}"));
    }
    let class = classify(&parse_numstat(&diff.stdout), &ReviewConfig::from_env());

    let id = format!("pr-{pr}-{}", std::process::id());
    let title = format!("review PR #{pr}: {}", text("title"));
    let host = RunHost::for_review(repo.clone(), pr, &id, head_ref, base.clone(), run_id, &title, agent.map(str::to_string));
    if class.needs_review() {
        // Refused here rather than recorded as a failed review.
        let agents = crate::load_config().map(|c| c.agents).unwrap_or_default();
        let client = crate::launch::resolve_client("reviewer", agent, &agents, &crate::launch::Probe::real())?;
        // Only Claude takes tool permissions that leave nothing able to run the PR.
        if client.client != "claude" {
            return Err(format!("the reviewer of --mode review covers Claude only, not {}: pass --agent claude", client.client));
        }
    }
    let ctx = ReviewCtx { repo: &repo, run: Some(run_id), parent: None, issue: 0, title: &title, pr: Some(pr), base: &base };
    let mut reads = 0;
    let head = || {
        reads += 1;
        // The first read is the commit the class was computed on; later ones see a new push.
        if reads == 1 { sha.clone() } else { read_head(&repo, pr) }
    };
    let log_since = |seq| crate::log::log_dir().map(|d| crate::log::read_since(&d, seq)).unwrap_or_default();
    let before = log_since(0).last().and_then(|e| e["seq"].as_u64()).unwrap_or(0);
    let outcome = gate(&ctx, &class, head, |round| host.review(pr, round), |_| false);

    // The log is what `cdamux merge` reads, and its writers are fail-open: report what this
    // review wrote there, never an older verdict of the same head.
    let events = log_since(before);
    let root = repo.display().to_string();
    let recorded = events.iter().rev().find(|e| e["type"] == "review.verdict" && e["repo"] == root && e["data"]["pr"] == pr && e["data"]["sha"] == sha);
    let Some(verdict) = recorded.and_then(|e| e["data"]["verdict"].as_str()) else {
        let message = format!("review PR #{pr}: no verdict recorded {}", outcome.reason);
        return Ok(Reviewed { rc: 1, message });
    };
    let reason = recorded.and_then(|e| e["data"]["reason"].as_str()).unwrap_or("");
    let mut findings = if class.needs_review() { format!("; findings: {}", host.review_log(1).display()) } else { String::new() };
    // A stale or crashed review is recorded `error`: nothing of it is to card.
    if verdict == "approved" {
        findings.push_str(&crate::run_review::cards_note(host.review_cards()));
    }
    Ok(Reviewed {
        rc: u8::from(!matches!(verdict, "approved" | "skipped")),
        message: format!("review PR #{pr}: {verdict} (head {}): {reason}{findings}", sha.get(..7).unwrap_or(&sha)),
    })
}

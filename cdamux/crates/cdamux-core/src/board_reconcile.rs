//! `cdamux board reconcile` (PLAN-681 slice 10, ADR-016 §3b): an `in-progress|in-review` card
//! whose PR merged into the default branch on or after the card's `updated` day moves to
//! `done`. The drift rule is the one of the live board (`board_index::board_drift`).
//!
//! Modes: report (default), `--write` (cards of the work tree), `--pr` (one commit of
//! `status`/`updated` lines on a `board/reconcile-*` branch, a foam-only PR, merged under the
//! merge lock, then the cards' issues closed). A PR that stays open (checks not green) is landed
//! by the next reconcile; a stale one is closed. Idempotent: once the cards are `done` on the
//! default branch there is no drift, so the second run changes nothing.

use crate::board_index::{board_drift, foam_board_cards, gh_default_and_merged, rfc3339_now, BoardCard, BoardDrift, MergedPr};
use crate::merge::{agents_allow_no_checks, classify_checks, repo_root, run_in, take_lock, Checks, Merger, Opts, Paths, Stop};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const COMMIT_MSG: &str = "chore(foam): reconcile board with merged PRs";
const BRANCH_PREFIX: &str = "board/reconcile-";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Report,
    Write,
    Pr,
}

/// Reconcile the board of `dir`'s repo. Every line of the result is a report line; an error
/// means the board was left as it was.
pub fn run(dir: &Path, mode: Mode) -> Result<Vec<String>, String> {
    let repo = repo_root(dir);
    let (default, merged) = gh_default_and_merged(&repo)
        .ok_or("cannot read the default branch or the merged PRs (gh); board unchanged")?;
    if mode == Mode::Pr {
        return land(&repo, &default, &merged);
    }
    let cards = foam_board_cards(&repo);
    let drift = board_drift(&cards, &merged);
    let mut lines = report(&drift);
    if mode == Mode::Write {
        for d in &drift {
            mark_done(&card_path(&repo, &d.slug), &today())?;
        }
        lines.push(format!("board: marked {} card(s) done in the work tree", drift.len()));
    }
    Ok(lines)
}

fn report(drift: &[BoardDrift]) -> Vec<String> {
    if drift.is_empty() {
        return vec!["board: no drift".into()];
    }
    drift.iter().map(|d| format!("drift\t{}\t{}\tPR #{}", d.slug, d.status, d.pr)).collect()
}

fn card_path(root: &Path, slug: &str) -> PathBuf {
    root.join("foam/board").join(format!("{slug}.md"))
}

fn today() -> String {
    rfc3339_now()[..10].to_string()
}

/// `status: done` and `updated: <day>` in the frontmatter; every other byte is kept.
fn set_done(text: &str, day: &str) -> String {
    let mut fences = 0;
    text.split_inclusive('\n')
        .map(|line| {
            if line.trim_end() == "---" {
                fences += 1;
            }
            let eol = &line[line.trim_end_matches(['\r', '\n']).len()..];
            match (fences == 1, line.split_once(':').map(|(k, _)| k)) {
                (true, Some("status")) => format!("status: done{eol}"),
                (true, Some("updated")) => format!("updated: {day}{eol}"),
                _ => line.to_string(),
            }
        })
        .collect()
}

fn mark_done(path: &Path, day: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    fs::write(path, set_done(&text, day)).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// True when a diff touches `foam/board/` only and changes nothing but `status:` / `updated:`
/// lines: the narrowest slice of the ADR-016 allowlist, checked before anything is published.
fn status_only(names: &str, patch: &str) -> bool {
    let paths: Vec<&str> = names.lines().filter(|l| !l.is_empty()).collect();
    !paths.is_empty()
        && paths.iter().all(|p| p.starts_with("foam/board/"))
        && patch
            .lines()
            .filter(|l| l.starts_with(['+', '-']) && !l.starts_with("+++ ") && !l.starts_with("--- "))
            .all(|l| l[1..].starts_with("status: ") || l[1..].starts_with("updated: "))
}

/// Temp worktree on `origin/<default>`, removed (with its branch) on drop.
struct TempWt {
    repo: PathBuf,
    path: PathBuf,
    branch: Option<String>,
}

impl Drop for TempWt {
    fn drop(&mut self) {
        let p = self.path.display().to_string();
        let _ = run_in(&self.repo, "git", &["worktree", "remove", "--force", &p]);
        let _ = fs::remove_dir_all(&self.path);
        let _ = run_in(&self.repo, "git", &["worktree", "prune"]);
        if let Some(b) = &self.branch {
            let _ = run_in(&self.repo, "git", &["branch", "-q", "-D", b]);
        }
    }
}

fn git_ok(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = run_in(dir, "git", args);
    if o.ok {
        Ok(o.line().to_string())
    } else {
        Err(format!("git {}: {}", args.join(" "), o.stderr.lines().last().unwrap_or("failed").trim()))
    }
}

/// `--pr`: under the merge lock, land an open reconcile PR or open a new one.
fn land(repo: &Path, default: &str, merged: &[MergedPr]) -> Result<Vec<String>, String> {
    let mut lock = take_lock(repo).map_err(|code| format!("merge lock not taken (exit {code})"))?;
    let res = land_locked(repo, default, merged);
    lock.release();
    res
}

fn land_locked(repo: &Path, default: &str, merged: &[MergedPr]) -> Result<Vec<String>, String> {
    git_ok(repo, &["fetch", "-q", "origin", default])?;
    let base = format!("origin/{default}");
    if let Some((num, head, body)) = open_reconcile_pr(repo) {
        git_ok(repo, &["fetch", "-q", "origin", &head])?;
        let origin_head = format!("origin/{head}");
        if run_in(repo, "git", &["merge-base", "--is-ancestor", &base, &origin_head]).ok {
            let range = format!("{base}...{origin_head}");
            let names = git_ok(repo, &["diff", "--name-only", "--no-renames", &range])?;
            let patch = git_ok(repo, &["diff", "-U0", "--no-renames", &range])?;
            if !status_only(&names, &patch) {
                return Ok(vec![format!("board: reconcile PR #{num} holds more than status/updated lines; left for the maintainer")]);
            }
            return Ok(vec![land_pr(repo, num, &issues_of(&body))]);
        }
        let n = num.to_string();
        let msg = format!("Superseded: behind {default}; the board reconcile regenerates it.");
        let closed = run_in(repo, "gh", &["pr", "close", &n, "--delete-branch", "--comment", &msg]);
        if !closed.ok {
            return Err(format!("cannot close stale reconcile PR #{num}"));
        }
    }
    open_and_land(repo, default, merged, &base)
}

/// New reconcile PR from the drift of `origin/<default>`'s cards, then one landing attempt.
fn open_and_land(repo: &Path, default: &str, merged: &[MergedPr], base: &str) -> Result<Vec<String>, String> {
    let orch = repo.join(".orch");
    fs::create_dir_all(&orch).map_err(|e| format!("cannot create {}: {e}", orch.display()))?;
    let mut wt = TempWt { repo: repo.to_path_buf(), path: orch.join(format!("board-reconcile.{}", std::process::id())), branch: None };
    git_ok(repo, &["worktree", "add", "-q", "--detach", &wt.path.display().to_string(), base])?;
    let cards = foam_board_cards(&wt.path);
    let drift = board_drift(&cards, merged);
    if drift.is_empty() {
        return Ok(report(&drift));
    }
    let day = today();
    for d in &drift {
        mark_done(&card_path(&wt.path, &d.slug), &day)?;
    }
    git_ok(&wt.path, &["add", "foam/board"])?;
    let names = git_ok(&wt.path, &["diff", "--cached", "--name-only", "--no-renames", base])?;
    let patch = git_ok(&wt.path, &["diff", "--cached", "-U0", "--no-renames", base])?;
    if !status_only(&names, &patch) {
        return Err("reconcile diff is not limited to foam/board status/updated lines; nothing published".into());
    }
    let branch = format!("{BRANCH_PREFIX}{}-{}", day.replace('-', ""), std::process::id());
    git_ok(&wt.path, &["checkout", "-q", "-b", &branch])?;
    wt.branch = Some(branch.clone());
    git_ok(&wt.path, &["commit", "-q", "-m", COMMIT_MSG])?;
    git_ok(&wt.path, &["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")])?;
    let issues: Vec<u64> = drift.iter().filter_map(|d| issue_of(&cards, &d.slug)).collect();
    let rows: String = drift.iter().map(|d| format!("- {} (PR #{})\n", d.slug, d.pr)).collect();
    let body = format!(
        "Cards whose PR is merged, moved to `done` by `cdamux board reconcile --pr` (ADR-016 §3b). \
         Their GitHub issues close after this PR merges.\n\n{rows}\nIssues: {}\n",
        issues.iter().map(u64::to_string).collect::<Vec<_>>().join(" ")
    );
    let created = run_in(repo, "gh", &["pr", "create", "--base", default, "--head", &branch, "--title", COMMIT_MSG, "--body", &body]);
    let num = created.ok.then(|| pr_number(created.line())).flatten().ok_or("cannot open the reconcile PR")?;
    let mut lines = report(&drift);
    lines.push(land_pr(repo, num, &issues));
    Ok(lines)
}

fn issue_of(cards: &[BoardCard], slug: &str) -> Option<u64> {
    cards.iter().find(|c| c.slug == slug)?.github_issue
}

/// Number of a PR from the URL `gh pr create` prints.
fn pr_number(url: &str) -> Option<u64> {
    url.rsplit('/').next()?.trim().parse().ok()
}

/// Same-repo open PR of a previous reconcile: `(number, head, body)`.
fn open_reconcile_pr(repo: &Path) -> Option<(u64, String, String)> {
    let out = run_in(repo, "gh", &["pr", "list", "--state", "open", "--json", "number,headRefName,isCrossRepository,body"]);
    let prs: Vec<Value> = serde_json::from_str(&out.stdout).ok()?;
    prs.iter().find_map(|p| {
        let head = p["headRefName"].as_str()?;
        (head.starts_with(BRANCH_PREFIX) && p["isCrossRepository"] == Value::Bool(false))
            .then(|| (p["number"].as_u64().unwrap_or(0), head.to_string(), p["body"].as_str().unwrap_or("").to_string()))
    })
}

/// The `Issues: 12 13` line of a reconcile PR body.
fn issues_of(body: &str) -> Vec<u64> {
    body.lines()
        .find_map(|l| l.strip_prefix("Issues:"))
        .map(|rest| rest.split_whitespace().filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_default()
}

/// One attempt, no CI wait (the caller holds the merge lock): green checks, then the merge under
/// the lock. A PR left open is retried by the next reconcile. The diff is already known to be
/// status-only, stricter than the ADR-016 allowlist, so the verdict gate has nothing to read.
fn land_pr(repo: &Path, num: u64, issues: &[u64]) -> String {
    let n = num.to_string();
    let checks = run_in(repo, "gh", &["pr", "checks", &n, "--json", "name,state,bucket"]);
    let allow_none = std::env::var("ORCH_ALLOW_NO_CHECKS").is_ok_and(|v| v == "1") || agents_allow_no_checks(repo);
    let state = classify_checks(checks.stdout.trim(), allow_none);
    if state != Checks::Green {
        return format!("board: reconcile PR #{num} checks {state:?}; left open for the next reconcile");
    }
    match Merger::new(repo, num, Opts { paths: Paths::Any, no_rebase: false }).merge() {
        Ok(_) => {
            let msg = format!("Done: card moved to done by board reconcile PR #{num}.");
            let failed: Vec<String> = issues
                .iter()
                .filter(|i| !run_in(repo, "gh", &["issue", "close", &i.to_string(), "--comment", &msg]).ok)
                .map(|i| format!("#{i}"))
                .collect();
            if failed.is_empty() {
                format!("board: merged reconcile PR #{num}")
            } else {
                format!("board: merged reconcile PR #{num}; could not close {}", failed.join(" "))
            }
        }
        Err(Stop::Refuse(why)) => format!("board: reconcile PR #{num} not merged ({why}); left open"),
        Err(Stop::Signal(sig)) => format!("board: reconcile PR #{num} interrupted (signal {sig}); left open"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: &str = "---\ntitle: \"t\"\nstatus: in-review\npriority: P2\nupdated: 2026-12-01\ngithub_issue: 7\n---\n\nstatus: body line stays\n";

    #[test]
    fn set_done_edits_only_the_frontmatter_lines() {
        let out = set_done(CARD, "2026-12-21");
        assert_eq!(
            out,
            "---\ntitle: \"t\"\nstatus: done\npriority: P2\nupdated: 2026-12-21\ngithub_issue: 7\n---\n\nstatus: body line stays\n"
        );
        assert_eq!(set_done(&out, "2026-12-21"), out, "idempotent");
        assert_eq!(set_done("---\r\nstatus: ready\r\n---\r\n", "d"), "---\r\nstatus: done\r\n---\r\n", "CRLF kept");
    }

    #[test]
    fn only_status_and_updated_lines_may_change() {
        let ok = "diff --git a/foam/board/1.md b/foam/board/1.md\n--- a/foam/board/1.md\n+++ b/foam/board/1.md\n@@ -3 +3 @@\n-status: in-review\n+status: done\n-updated: 2026-12-01\n+updated: 2026-12-21\n";
        assert!(status_only("foam/board/1.md\n", ok));
        assert!(!status_only("", ""), "an empty diff is nothing to publish");
        assert!(!status_only("foam/board/1.md\nREADME.md\n", ok), "path outside the board");
        assert!(!status_only("foam/board/1.md\n", "-title: a\n+title: b\n"), "another line");
    }

    #[test]
    fn issues_and_pr_number_are_read_back() {
        assert_eq!(issues_of("text\n\nIssues: 12 13\n"), vec![12, 13]);
        assert!(issues_of("Issues: \n").is_empty());
        assert_eq!(pr_number("https://github.com/o/r/pull/42\n"), Some(42));
        assert_eq!(pr_number("nope"), None);
    }
}

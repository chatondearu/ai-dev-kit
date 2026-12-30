//! `cdamux board reconcile` (PLAN-681 slice 10, ADR-016 §3b): an `in-progress|in-review` card
//! whose PR merged into the default branch on or after the card's `updated` day moves to
//! `done`. The drift rule is the one of the live board (`board_index::board_drift`).
//!
//! Modes: report (default), `--write` (cards of the work tree), `--pr` (one commit of
//! `status`/`updated` lines on a `board/reconcile-*` branch, a foam-only PR, merged under the
//! merge lock, then the cards' issues closed). A PR that stays open (checks not green) is landed
//! by the next reconcile; a stale one is closed. Idempotent: once the cards are `done` on the
//! default branch there is no drift, so the second run changes nothing.
//!
//! Every mode also lists the `backlog` cards that are scoped and no longer blocked (#1037), except
//! `--pr` when the open reconcile PR is left for the maintainer. Their status is never changed: a
//! human promotes, so `cdamux run --watch` starts nothing unapproved.
//!
//! The same step archives finished plans and their PRDs (#766, `board_archive`), in the same
//! commit, counting the drifted cards as `done`.

use crate::board_archive::{self, link_neutral, Moves};
use crate::board_index::{board_drift, foam_board_cards, gh_default_and_merged, is_card_filename, rfc3339_now, BoardCard, BoardDrift, MergedPr};
use crate::merge::{repo_root, run_in,take_lock, Checks, Merger, Opts, Paths, Stop};
use crate::run_review::{record_verdict, Verdict};
use crate::task_pick::{fm_get, has_section};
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
pub fn run(dir: &Path, mode: Mode, archive: bool) -> Result<Vec<String>, String> {
    // Report and `--write` act on the work tree of `dir`, `--pr` on the main checkout.
    let top = run_in(dir, "git", &["rev-parse", "--show-toplevel"]);
    let repo = match mode {
        Mode::Pr => repo_root(dir),
        _ if top.ok => PathBuf::from(top.line()),
        _ => dir.to_path_buf(),
    };
    let (default, merged) = gh_default_and_merged(&repo)
        .ok_or("cannot read the default branch or the merged PRs (gh); board unchanged")?;
    if mode == Mode::Pr {
        return land(&repo, &default, &merged, archive);
    }
    let cards = foam_board_cards(&repo);
    let drift = board_drift(&cards, &merged);
    let due = unblocked(&repo, &cards, &drift);
    let moves = archive_moves(&repo, cards, &drift, archive);
    let mut lines = report(&drift, &moves);
    lines.extend(due);
    if mode == Mode::Write {
        for d in &drift {
            mark_done(&card_path(&repo, &d.slug), &today())?;
        }
        board_archive::apply(&repo, &moves)?;
        lines.push(format!("board: marked {} card(s) done, archived {} file(s) in the work tree", drift.len(), moves.len()));
    }
    Ok(lines)
}

/// The archive moves once the drifted cards are `done`.
fn archive_moves(root: &Path, mut cards: Vec<BoardCard>, drift: &[BoardDrift], archive: bool) -> Moves {
    if !archive {
        return Moves::new();
    }
    for card in &mut cards {
        if drift.iter().any(|d| d.slug == card.slug) {
            card.status = "done".into();
        }
    }
    board_archive::plan_moves(root, &cards)
}

fn report(drift: &[BoardDrift], moves: &Moves) -> Vec<String> {
    let mut lines: Vec<String> = drift.iter().map(|d| format!("drift\t{}\t{}\tPR #{}", d.slug, d.status, d.pr)).collect();
    if lines.is_empty() {
        lines.push("board: no drift".into());
    }
    lines.extend(moves.iter().map(|(from, to)| format!("archive\t{from}\t{to}")));
    lines
}

/// `unblocked` report lines: `backlog` cards with `## Goal` and `## Acceptance` (or
/// `## Done when`) whose `blocked_by`, not empty, is all done. A drifted card counts as done.
/// Blockers resolve as in `foam-board.sh`: card slug or issue, `<n>-*` slug, and only when no
/// card file matches, a closed issue. A card with invalid frontmatter still blocks.
fn unblocked(root: &Path, cards: &[BoardCard], drift: &[BoardDrift]) -> Vec<String> {
    let files = card_files(root);
    let card_of = |blocker: &str| {
        let number = !blocker.is_empty() && blocker.bytes().all(|b| b.is_ascii_digit());
        files
            .iter()
            .find(|(slug, text)| slug == blocker || fm_get(text, "github_issue") == blocker)
            .or_else(|| files.iter().find(|(slug, _)| number && slug.starts_with(&format!("{blocker}-"))))
    };
    // The label of a done blocker, `None` while it still blocks.
    let done = |blocker: &String| match card_of(blocker) {
        Some((slug, _)) if drift.iter().any(|d| d.slug == *slug) => Some(format!("{blocker} (drift)")),
        Some((_, text)) => (fm_get(text, "status") == "done").then(|| blocker.clone()),
        None => (blocker.parse::<u64>().is_ok()
            && run_in(root, "gh", &["issue", "view", blocker, "--json", "state", "-q", ".state"]).line() == "CLOSED")
            .then(|| blocker.clone()),
    };
    let scoped = |slug: &str| {
        fs::read_to_string(card_path(root, slug))
            .is_ok_and(|text| has_section(&text, &["Goal"]) && has_section(&text, &["Acceptance", "Done when"]))
    };
    cards
        .iter()
        .filter(|c| c.status == "backlog" && !c.blocked_by.is_empty() && scoped(&c.slug))
        .filter_map(|c| {
            let labels: Vec<String> = c.blocked_by.iter().map(done).collect::<Option<_>>()?;
            Some(format!("unblocked\t{}\tblockers done: {}; promote to ready by hand", c.slug, labels.join(", ")))
        })
        .collect()
}

/// `(slug, text)` of every card file, the ones `foam_board_cards` rejects included.
fn card_files(root: &Path) -> Vec<(String, String)> {
    let Ok(entries) = fs::read_dir(root.join("foam/board")) else {
        return Vec::new();
    };
    let mut files: Vec<(String, String)> = entries
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let slug = name.strip_suffix(".md").filter(|_| is_card_filename(&name))?.to_string();
            let text = fs::read_to_string(card_path(root, &slug)).ok()?;
            Some((slug, text))
        })
        .collect();
    files.sort();
    files
}

fn card_path(root: &Path, slug: &str) -> PathBuf {
    root.join("foam/board").join(format!("{slug}.md"))
}

fn today() -> String {
    rfc3339_now()[..10].to_string()
}

/// `status: done` and `updated: <day>` in the frontmatter; every other byte is kept.
fn set_done(text: &str, day: &str) -> String {
    set_status(text, "done", day)
}

fn set_status(text: &str, status: &str, day: &str) -> String {
    let mut fences = 0;
    text.split_inclusive('\n')
        .map(|line| {
            if line.trim_end() == "---" {
                fences += 1;
            }
            let eol = &line[line.trim_end_matches(['\r', '\n']).len()..];
            match (fences == 1, line.split_once(':').map(|(k, _)| k)) {
                (true, Some("status")) => format!("status: {status}{eol}"),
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

/// The whole `base..head` diff is a reconcile: `status:` / `updated:` lines on cards, plans and
/// PRDs moved into the archive, and link paths rewritten in Markdown. Checked before anything
/// is published or merged.
fn publishable(dir: &Path, base: &str, head: &str) -> Result<bool, String> {
    let names = git_ok(dir, &["diff", "--name-status", "--no-renames", base, head])?;
    let show = |rev: &str, path: &str| {
        let o = run_in(dir, "git", &["show", &format!("{rev}:{path}")]);
        o.ok.then_some(o.stdout).ok_or_else(|| format!("cannot read {rev}:{path}"))
    };
    let mut added: Vec<&str> = names.lines().filter_map(|l| l.strip_prefix("A\t")).collect();
    for line in names.lines().filter(|l| !l.starts_with("A\t")) {
        let ok = match line.split_once('\t') {
            Some(("D", old)) if old.starts_with("foam/plans/") || old.starts_with("foam/prd/") => {
                let new = old.replacen("foam/", "foam/archive/", 1);
                match added.iter().position(|a| *a == new) {
                    Some(i) => {
                        added.swap_remove(i);
                        link_neutral(&show(base, old)?) == link_neutral(&show(head, &new)?)
                    }
                    None => false,
                }
            }
            Some(("M", path)) if path.ends_with(".md") => unchanged(path, &show(base, path)?, &show(head, path)?),
            _ => false,
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(added.is_empty() && !names.is_empty())
}

/// Nothing but link paths differs; a board card may also change its `status:` / `updated:`.
fn unchanged(path: &str, old: &str, new: &str) -> bool {
    let card = path.starts_with("foam/board/");
    let norm = |text: &str| {
        let text = if card { set_status(text, "", "") } else { text.to_string() };
        link_neutral(&text)
    };
    norm(old) == norm(new)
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
fn land(repo: &Path, default: &str, merged: &[MergedPr], archive: bool) -> Result<Vec<String>, String> {
    let mut lock = take_lock(repo).map_err(|code| format!("merge lock not taken (exit {code})"))?;
    let res = land_locked(repo, default, merged, archive);
    lock.release();
    res
}

fn land_locked(repo: &Path, default: &str, merged: &[MergedPr], archive: bool) -> Result<Vec<String>, String> {
    git_ok(repo, &["fetch", "-q", "origin", default])?;
    let base = format!("origin/{default}");
    if let Some((num, head, body)) = open_reconcile_pr(repo) {
        git_ok(repo, &["fetch", "-q", "origin", &head])?;
        let origin_head = format!("origin/{head}");
        if run_in(repo, "git", &["merge-base", "--is-ancestor", &base, &origin_head]).ok {
            if !publishable(repo, &base, &origin_head)? {
                return Ok(vec![format!("board: reconcile PR #{num} holds more than a reconcile; left for the maintainer")]);
            }
            // Read before landing: the PR head already holds its cards as `done`. A report
            // that cannot be built never stops the landing.
            let due = temp_wt(repo, &origin_head)
                .map(|wt| unblocked(&wt.path, &foam_board_cards(&wt.path), &[]))
                .unwrap_or_default();
            let checked = git_ok(repo, &["rev-parse", &origin_head])?;
            let mut lines = vec![land_pr(repo, num, (&checked, default), &issues_of(&body))];
            lines.extend(due);
            return Ok(lines);
        }
        let n = num.to_string();
        let msg = format!("Superseded: behind {default}; the board reconcile regenerates it.");
        let closed = run_in(repo, "gh", &["pr", "close", &n, "--delete-branch", "--comment", &msg]);
        if !closed.ok {
            return Err(format!("cannot close stale reconcile PR #{num}"));
        }
    }
    open_and_land(repo, default, merged, &base, archive)
}

/// Detached temp worktree of `rev` under `.orch/`.
fn temp_wt(repo: &Path, rev: &str) -> Result<TempWt, String> {
    let orch = repo.join(".orch");
    fs::create_dir_all(&orch).map_err(|e| format!("cannot create {}: {e}", orch.display()))?;
    let wt = TempWt { repo: repo.to_path_buf(), path: orch.join(format!("board-reconcile.{}", std::process::id())), branch: None };
    git_ok(repo, &["worktree", "add", "-q", "--detach", &wt.path.display().to_string(), rev])?;
    Ok(wt)
}

/// New reconcile PR from the drift of `origin/<default>`'s cards, then one landing attempt.
fn open_and_land(repo: &Path, default: &str, merged: &[MergedPr], base: &str, archive: bool) -> Result<Vec<String>, String> {
    let mut wt = temp_wt(repo, base)?;
    let cards = foam_board_cards(&wt.path);
    let drift = board_drift(&cards, merged);
    let due = unblocked(&wt.path, &cards, &drift);
    let moves = archive_moves(&wt.path, cards.clone(), &drift, archive);
    if drift.is_empty() && moves.is_empty() {
        let mut lines = report(&drift, &moves);
        lines.extend(due);
        return Ok(lines);
    }
    let day = today();
    for d in &drift {
        mark_done(&card_path(&wt.path, &d.slug), &day)?;
    }
    let rewritten = board_archive::apply(&wt.path, &moves)?;
    let mut add = vec!["add", "--", "foam/board"];
    add.extend(rewritten.iter().map(String::as_str));
    git_ok(&wt.path, &add)?;
    let branch = format!("{BRANCH_PREFIX}{}-{}", day.replace('-', ""), std::process::id());
    git_ok(&wt.path, &["checkout", "-q", "-b", &branch])?;
    wt.branch = Some(branch.clone());
    git_ok(&wt.path, &["commit", "-q", "-m", COMMIT_MSG])?;
    if !publishable(&wt.path, base, "HEAD")? {
        return Err("reconcile commit holds more than statuses, moves and link paths; nothing published".into());
    }
    git_ok(&wt.path, &["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")])?;
    let issues: Vec<u64> = drift.iter().filter_map(|d| issue_of(&cards, &d.slug)).collect();
    let rows: String = drift.iter().map(|d| format!("- {} (PR #{})\n", d.slug, d.pr)).collect();
    let archived: String = moves.iter().map(|(from, to)| format!("- {from} -> {to}\n")).collect();
    let body = format!(
        "Cards whose PR is merged, moved to `done` by `cdamux board reconcile --pr` (ADR-016 §3b). \
         Their GitHub issues close after this PR merges.\n\n{rows}{archived}\nIssues: {}\n",
        issues.iter().map(u64::to_string).collect::<Vec<_>>().join(" ")
    );
    let created = run_in(repo, "gh", &["pr", "create", "--base", default, "--head", &branch, "--title", COMMIT_MSG, "--body", &body]);
    let num = created.ok.then(|| pr_number(created.line())).flatten().ok_or("cannot open the reconcile PR")?;
    let mut lines = report(&drift, &moves);
    let checked = git_ok(&wt.path, &["rev-parse", "HEAD"])?;
    lines.push(land_pr(repo, num, (&checked, default), &issues));
    lines.extend(due);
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
/// the lock. Only checks not reported at all are waited for, up to `ORCH_CI_NO_CHECKS_GRACE`.
/// A PR left open is retried by the next reconcile. The diff of `head` is already
/// known to be `publishable` (no content change), so it is recorded as `skipped` for the merge
/// gate: a PR head that moved since is stale there.
fn land_pr(repo: &Path, num: u64, (head, base): (&str, &str), issues: &[u64]) -> String {
    let merger = Merger::new(repo, num, Opts { paths: Paths::Any, no_rebase: false, no_verdict: None });
    let interrupted = |sig| format!("board: reconcile PR #{num} interrupted (signal {sig}); left open");
    let state = match merger.checks_now() {
        Ok(state) => state,
        Err(Stop::Refuse(why)) => return format!("board: reconcile PR #{num} not merged ({why}); left open"),
        Err(Stop::Signal(sig)) => return interrupted(sig),
    };
    if state != Checks::Green {
        return format!("board: reconcile PR #{num} checks {state:?}; left open for the next reconcile");
    }
    let reason = "board reconcile: statuses, moves and link paths only";
    record_verdict(&repo_root(repo), num, Verdict::Skipped, (head, base), reason, "cdamux-board");
    match merger.merge() {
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
        Err(Stop::Signal(sig)) => interrupted(sig),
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
    fn only_status_updated_and_link_paths_may_change() {
        let done = set_done(CARD, "2026-12-21");
        assert!(unchanged("foam/board/1.md", CARD, &done));
        assert!(!unchanged("doc/a.md", CARD, &done), "status lines only count on a card");
        assert!(!unchanged("foam/board/1.md", CARD, &done.replace("\"t\"", "\"u\"")), "another line");
        assert!(unchanged("foam/index.md", "[[plans/PLAN-1]]", "[[archive/plans/PLAN-1]]"));
        assert!(!unchanged("foam/index.md", "[[plans/PLAN-1]]", "[[plans/PLAN-2]]"));
    }

    #[test]
    fn unblocked_lists_only_scoped_backlog_cards_with_every_blocker_done() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("foam/board")).unwrap();
        let put = |slug: &str, status: &str, blocked: &str, body: &str| {
            let text = format!("---\nstatus: {status}\npriority: P2\nupdated: 2026-12-01\nblocked_by: [{blocked}]\n---\n{body}");
            std::fs::write(card_path(tmp.path(), slug), text).unwrap();
        };
        let contract = "## Goal\n## Acceptance\n";
        put("1-a", "done", "", contract);
        put("merged", "in-review", "", contract);
        put("open", "ready", "", contract);
        put("due", "backlog", "1, merged", "## Goal\n## Done when\n");
        put("still-blocked", "backlog", "1, open", contract);
        put("unknown-blocker", "backlog", "no-such-card", contract);
        put("no-goal", "backlog", "1", "## Acceptance\n");
        put("no-acceptance", "backlog", "1", "## Goal\n");
        put("never-blocked", "backlog", "", contract);
        put("already-ready", "ready", "1", contract);
        // Invalid status: not a parsed card, but it still blocks; gh is never asked.
        put("2-odd", "review", "", contract);
        put("behind-odd", "backlog", "2", contract);
        let drift = [BoardDrift { slug: "merged".into(), status: "in-review".into(), pr: 5 }];
        let lines = unblocked(tmp.path(), &foam_board_cards(tmp.path()), &drift);
        assert_eq!(lines, ["unblocked\tdue\tblockers done: 1, merged (drift); promote to ready by hand"]);
    }

    #[test]
    fn issues_and_pr_number_are_read_back() {
        assert_eq!(issues_of("text\n\nIssues: 12 13\n"), vec![12, 13]);
        assert!(issues_of("Issues: \n").is_empty());
        assert_eq!(pr_number("https://github.com/o/r/pull/42\n"), Some(42));
        assert_eq!(pr_number("nope"), None);
    }
}

//! `cdamux board reconcile` end to end (PLAN-681 slice 10, ADR-016 §3b): a merged-PR card, an
//! open-PR card and an untouched card give one commit with two changed lines (`status`,
//! `updated`) on the default branch, the second run is a no-op, and a PR left open for pending
//! checks is landed by the next run. A bare origin and a `gh` stub that really rebase-merges.

use cdamux_core::hermetic::Command;
use std::path::{Path, PathBuf};
use std::process::Output;

const GIT_ENV: [(&str, &str); 4] =
    [("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@t")];

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).envs(GIT_ENV).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn card(status: &str, issue: u32) -> String {
    format!("---\ntitle: \"card {issue}\"\nstatus: {status}\npriority: P2\nupdated: 2026-12-01\ngithub_issue: {issue}\n---\n\nbody\n")
}

fn gh_stub(origin: &Path, stub: &Path) -> String {
    let (o, s) = (origin.display(), stub.display());
    format!(
        r#"#!/usr/bin/env bash
echo "$*" >>"{s}/gh.log"
case "$*" in
  *rebaseMergeAllowed*) echo true ;;
  *"repo view"*nameWithOwner*) echo '{{"nameWithOwner":"o/r","defaultBranchRef":{{"name":"main"}}}}' ;;
  *"pr list"*"--state merged"*)
    [ ! -e "{s}/list-fail" ] || exit 1
    echo '[{{"number":5,"headRefName":"feat/1-issue-1","baseRefName":"main","mergedAt":"2026-12-10T10:00:00Z","closingIssuesReferences":[]}}]' ;;
  *"pr list"*"--state open"*) cat "{s}/open.json" 2>/dev/null || echo '[]' ;;
  *"pr create"*)
    while [ $# -gt 0 ]; do
      case "$1" in --head) echo "$2" >"{s}/pr-9" ;; --body) printf '%s' "$2" >"{s}/pr-9.body" ;; esac
      shift
    done
    echo "https://github.com/o/r/pull/9" ;;
  *"pr checks"*)
    # Real gh on a PR without checks: empty stdout, exit 1. `late`: only the first answer.
    state="$(cat "{s}/checks")"
    if [ "$state" = none ] || [ "$state" = late ]; then
      [ "$state" = none ] || echo pending >"{s}/checks"
      echo "no checks reported on the 'x' branch" >&2; exit 1
    fi
    if [ "$state" = green ]; then echo '[{{"name":"ci","state":"SUCCESS","bucket":"pass"}}]'
    else echo '[{{"name":"ci","state":"PENDING","bucket":"pending"}}]'; fi ;;
  *"pr view"*baseRefName*) echo main ;;
  *"pr view"*headRefName*) cat "{s}/pr-$3" ;;
  *"pr view"*) echo '{{"mergeable":"MERGEABLE","state":"OPEN"}}' ;;
  *"issue view"*) echo CLOSED ;;
  *"pr merge"*)
    [ ! -e "{s}/merge-fail" ] || {{ echo "stub: merge refused" >&2; exit 1; }}
    set -e
    br="$(cat "{s}/pr-$3")"
    gc="{s}/gh-clone"
    rm -rf "$gc"; git clone -q "{o}" "$gc"
    git -C "$gc" checkout -q -B tmp "origin/$br"
    git -C "$gc" rebase -q origin/main
    git -C "$gc" push -q origin tmp:main ;;
  *) exit 0 ;;
esac
"#
    )
}

struct Lab {
    tmp: tempfile::TempDir,
}

impl Lab {
    fn new(checks: &str) -> Self {
        let lab = Lab { tmp: tempfile::tempdir().unwrap() };
        let (origin, repo) = (lab.origin(), lab.repo());
        std::fs::create_dir_all(lab.stub()).unwrap();
        git(lab.tmp.path(), &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        git(lab.tmp.path(), &["init", "-q", "-b", "main", repo.to_str().unwrap()]);
        std::fs::create_dir_all(repo.join("foam/board")).unwrap();
        // 1: PR merged after `updated`. 2: its PR is still open. 3: untouched.
        for (slug, status, issue) in [("1", "in-review", 1), ("2", "in-progress", 2), ("3", "ready", 3)] {
            std::fs::write(repo.join(format!("foam/board/{slug}.md")), card(status, issue)).unwrap();
        }
        // 4: scoped, waits for card 1 only (#1037).
        let waiting = card("backlog", 4).replace("---\n\nbody", "blocked_by: [1]\n---\n\n## Goal\n\n## Acceptance");
        std::fs::write(repo.join("foam/board/4.md"), waiting).unwrap();
        // 6 has an invalid status: it still blocks 5, although gh says its issue is closed.
        std::fs::write(repo.join("foam/board/6-odd.md"), card("review", 6)).unwrap();
        let held = card("backlog", 5).replace("---\n\nbody", "blocked_by: [6]\n---\n\n## Goal\n\n## Acceptance");
        std::fs::write(repo.join("foam/board/5.md"), held).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "init"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "main"]);
        std::fs::write(lab.stub().join("checks"), checks).unwrap();
        let gh = lab.stub().join("gh");
        std::fs::write(&gh, gh_stub(&origin, &lab.stub())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        lab
    }

    fn origin(&self) -> PathBuf {
        self.tmp.path().join("origin.git")
    }
    fn repo(&self) -> PathBuf {
        self.tmp.path().join("repo")
    }
    fn stub(&self) -> PathBuf {
        self.tmp.path().join("stub")
    }

    fn reconcile(&self, flags: &[&str]) -> Output {
        self.reconcile_with_grace(flags, "0")
    }

    /// `grace`: `ORCH_CI_NO_CHECKS_GRACE`, in seconds.
    fn reconcile_with_grace(&self, flags: &[&str], grace: &str) -> Output {
        self.reconcile_with(flags, grace, "0.05")
    }

    /// `poll`: `ORCH_CI_POLL`, in seconds.
    fn reconcile_with(&self, flags: &[&str], grace: &str, poll: &str) -> Output {
        let path = format!("{}:{}", self.stub().display(), std::env::var("PATH").unwrap_or_default());
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(["board", "reconcile", "--repo", self.repo().to_str().unwrap()])
            .args(flags)
            .current_dir(self.tmp.path())
            .envs(GIT_ENV)
            .env("PATH", path)
            .env("CDAMUX_HOME", self.tmp.path().join("home/cdamux"))
            .env("HOME", self.tmp.path().join("home"))
            .env("ORCH_MERGE_LOCK_WAIT", "3")
            .env("ORCH_MERGEABLE_WAIT", "0")
            .env("ORCH_CI_NO_CHECKS_GRACE", grace)
            .env("ORCH_CI_POLL", poll)
            .env_remove("ORCH_RUN_ID")
            .env_remove("GH_REPO")
            .output()
            .unwrap()
    }

    fn commits(&self) -> usize {
        git(&self.origin(), &["rev-list", "--count", "refs/heads/main"]).parse().unwrap()
    }

    fn gh_log(&self) -> String {
        std::fs::read_to_string(self.stub().join("gh.log")).unwrap_or_default()
    }
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn report_changes_nothing_and_write_marks_the_work_tree_only() {
    let lab = Lab::new("green");
    let out = lab.reconcile(&[]);
    assert!(out.status.success(), "{}", text(&out));
    let shown = text(&out);
    assert!(shown.contains("drift\t1\tin-review\tPR #5"), "{shown}");
    assert!(!shown.contains("drift\t2") && !shown.contains("drift\t3"), "{shown}");
    assert!(shown.contains("unblocked\t4\tblockers done: 1 (drift);"), "{shown}");
    assert!(!shown.contains("unblocked\t5\t"), "{shown}");
    assert!(std::fs::read_to_string(lab.repo().join("foam/board/1.md")).unwrap().contains("status: in-review"));
    let out = lab.reconcile(&["--write"]);
    assert!(out.status.success(), "{}", text(&out));
    let card1 = std::fs::read_to_string(lab.repo().join("foam/board/1.md")).unwrap();
    assert!(card1.contains("status: done"), "--write marks the card in the work tree: {card1}");
    assert!(text(&out).contains("unblocked\t4\t"), "{}", text(&out));
    assert!(std::fs::read_to_string(lab.repo().join("foam/board/4.md")).unwrap().contains("status: backlog"));
    assert!(std::fs::read_to_string(lab.repo().join("foam/board/2.md")).unwrap().contains("status: in-progress"));
    assert!(std::fs::read_to_string(lab.repo().join("foam/board/3.md")).unwrap().contains("status: ready"));
    assert_eq!(lab.commits(), 1, "no commit without --pr");
}

#[test]
fn one_commit_with_two_changed_lines_then_a_second_run_is_a_no_op() {
    let lab = Lab::new("green");
    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("merged reconcile PR #9"), "{}", text(&out));
    assert_eq!(lab.commits(), 2, "exactly one commit landed");
    let origin = lab.origin();
    assert_eq!(git(&origin, &["log", "-1", "--format=%s", "refs/heads/main"]), "chore(foam): reconcile board with merged PRs");
    assert_eq!(git(&origin, &["diff", "--numstat", "refs/heads/main~1", "refs/heads/main"]), "2\t2\tfoam/board/1.md", "status and updated of card 1 only");
    let done = git(&origin, &["show", "refs/heads/main:foam/board/1.md"]);
    assert!(done.contains("status: done"), "{done}");
    assert!(text(&out).contains("unblocked\t4\t"), "{}", text(&out));
    assert!(git(&origin, &["show", "refs/heads/main:foam/board/4.md"]).contains("status: backlog"), "reported, never promoted");
    assert!(lab.gh_log().contains("issue close 1 "), "the card's issue closes after the merge: {}", lab.gh_log());

    let before = lab.gh_log().matches("pr create").count();
    let again = lab.reconcile(&["--pr"]);
    assert!(again.status.success(), "{}", text(&again));
    assert!(text(&again).contains("no drift"), "{}", text(&again));
    assert_eq!(lab.commits(), 2, "the second run changes nothing");
    assert_eq!(lab.gh_log().matches("pr create").count(), before, "and opens no PR");
}

/// Adds a finished plan (card 1, done by this run), a partial one and one naming a missing card.
fn add_plans(lab: &Lab) {
    let repo = lab.repo();
    let plan = |issues: &str, prd: &str| format!("- **PRD**: [[../prd/{prd}|p]]\n- **GitHub**: {issues}\n\n[c](../board/1.md)\n");
    for (path, body) in [
        ("foam/plans/PLAN-1-done.md", plan("#1", "PRD-1-x")),
        ("foam/plans/PLAN-2-partial.md", plan("#1, #2", "PRD-2-y")),
        ("foam/plans/PLAN-4-missing.md", plan("#1 — slices #99", "PRD-2-y")),
        ("foam/prd/PRD-1-x.md", "# PRD 1\n- **GitHub**: #1\n".to_string()),
        ("foam/prd/PRD-2-y.md", "# PRD 2\n- **GitHub**: #1\n".to_string()),
        // Plans done, but the epic card is missing (PRD-5) or still ready (PRD-6): the PRD stays.
        ("foam/plans/PLAN-5-epic-missing.md", plan("#1", "PRD-5-m")),
        ("foam/plans/PLAN-6-epic-open.md", plan("#1", "PRD-6-o")),
        ("foam/prd/PRD-5-m.md", "# PRD 5\n- **GitHub**: #55\n".to_string()),
        ("foam/prd/PRD-6-o.md", "# PRD 6\n- **GitHub**: #3\n".to_string()),
        ("foam/index.md", "[[plans/PLAN-1-done\\|one]] [[prd/PRD-1-x]] [[plans/PLAN-2-partial]]\n".to_string()),
        ("doc/a.md", "[plan](../foam/plans/PLAN-1-done.md)\n".to_string()),
    ] {
        std::fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
        std::fs::write(repo.join(path), body).unwrap();
    }
    // The finishing card links its own plan: one diff with a status and a link change.
    let linked = card("in-review", 1) + "[[../plans/PLAN-1-done]]\n";
    std::fs::write(repo.join("foam/board/1.md"), linked).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "plans"]);
    git(&repo, &["push", "-q", "origin", "main"]);
}

#[test]
fn a_finished_plan_is_archived_in_the_reconcile_commit_once() {
    let lab = Lab::new("green");
    add_plans(&lab);
    let moves = "archive\tfoam/plans/PLAN-1-done.md\tfoam/archive/plans/PLAN-1-done.md";

    let out = lab.reconcile(&["--dry-run"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains(moves) && text(&out).contains("foam/archive/prd/PRD-1-x.md"), "{}", text(&out));
    assert!(!text(&out).contains("PLAN-2") && !text(&out).contains("PLAN-4") && !text(&out).contains("PRD-2"), "{}", text(&out));
    assert!(text(&out).contains("PLAN-5-epic-missing") && text(&out).contains("PLAN-6-epic-open"), "{}", text(&out));
    assert!(!text(&out).contains("PRD-5") && !text(&out).contains("PRD-6"), "an open epic keeps its PRD: {}", text(&out));
    assert_eq!(git(&lab.repo(), &["status", "--porcelain", "--", "foam", "doc"]), "", "--dry-run changes nothing");
    let skipped = lab.reconcile(&["--no-archive"]);
    assert!(!text(&skipped).contains("archive\t"), "{}", text(&skipped));

    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("merged reconcile PR #9"), "{}", text(&out));
    assert_eq!(lab.commits(), 3, "one reconcile commit");
    let origin = lab.origin();
    let show = |path: &str| git(&origin, &["show", &format!("refs/heads/main:{path}")]);
    assert_eq!(
        git(&origin, &["diff", "--name-status", "--no-renames", "refs/heads/main~1", "refs/heads/main"]),
        "M\tdoc/a.md\nA\tfoam/archive/plans/PLAN-1-done.md\nA\tfoam/archive/plans/PLAN-5-epic-missing.md\nA\tfoam/archive/plans/PLAN-6-epic-open.md\nA\tfoam/archive/prd/PRD-1-x.md\nM\tfoam/board/1.md\nM\tfoam/index.md\nD\tfoam/plans/PLAN-1-done.md\nD\tfoam/plans/PLAN-5-epic-missing.md\nD\tfoam/plans/PLAN-6-epic-open.md\nD\tfoam/prd/PRD-1-x.md"
    );
    assert_eq!(show("foam/index.md"), "[[archive/plans/PLAN-1-done\\|one]] [[archive/prd/PRD-1-x]] [[plans/PLAN-2-partial]]");
    assert_eq!(show("doc/a.md"), "[plan](../foam/archive/plans/PLAN-1-done.md)");
    let plan = show("foam/archive/plans/PLAN-1-done.md");
    assert!(plan.contains("[[../prd/PRD-1-x|p]]") && plan.contains("[c](../../board/1.md)"), "{plan}");

    let linked = show("foam/board/1.md");
    assert!(linked.contains("status: done") && linked.contains("[[../archive/plans/PLAN-1-done]]"), "{linked}");

    let again = lab.reconcile(&["--pr"]);
    assert!(text(&again).contains("no drift") && !text(&again).contains("archive\t"), "{}", text(&again));
    assert_eq!(lab.commits(), 3, "the second run changes nothing");
}

#[test]
fn a_failing_gh_list_leaves_the_board_unchanged() {
    let lab = Lab::new("green");
    std::fs::write(lab.stub().join("list-fail"), "").unwrap();
    for flags in [["--write"], ["--pr"]] {
        let out = lab.reconcile(&flags);
        assert!(!out.status.success(), "{}", text(&out));
        assert!(text(&out).contains("board unchanged"), "{}", text(&out));
    }
    assert_eq!(git(&lab.repo(), &["status", "--porcelain", "--", "foam"]), "");
    assert_eq!(lab.commits(), 1);
}

#[test]
fn a_refused_merge_closes_no_issue() {
    let lab = Lab::new("green");
    std::fs::write(lab.stub().join("merge-fail"), "").unwrap();
    let out = lab.reconcile(&["--pr"]);
    assert!(text(&out).contains("not merged"), "{}", text(&out));
    assert_eq!(lab.commits(), 1);
    assert!(!lab.gh_log().contains("issue close"), "{}", lab.gh_log());
}

/// Leaves reconcile PR #9 open on pending checks, then lists it as PR #41 with green checks.
/// Returns its head branch.
fn open_reconcile_pr(lab: &Lab, cross_repository: bool) -> String {
    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    let head = std::fs::read_to_string(lab.stub().join("pr-9")).unwrap().trim().to_string();
    let open = serde_json::json!([{"number": 41, "headRefName": head, "isCrossRepository": cross_repository, "body": "Issues: 1\n"}]);
    std::fs::write(lab.stub().join("open.json"), open.to_string()).unwrap();
    std::fs::write(lab.stub().join("pr-41"), &head).unwrap();
    std::fs::write(lab.stub().join("checks"), "green").unwrap();
    std::fs::write(lab.stub().join("gh.log"), "").unwrap();
    head
}

#[test]
fn a_fork_pr_on_a_reconcile_branch_is_ignored() {
    let lab = Lab::new("pending");
    let head = open_reconcile_pr(&lab, true);
    // The next run names its branch after its own pid: free the listed one as a fork would.
    git(&lab.origin(), &["branch", "-D", &head]);
    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(!lab.gh_log().contains("pr merge 41"), "{}", lab.gh_log());
    assert!(lab.gh_log().contains("pr create"), "{}", lab.gh_log());
}

#[test]
fn an_open_reconcile_pr_with_extra_changes_is_left_for_the_maintainer() {
    let lab = Lab::new("pending");
    let head = open_reconcile_pr(&lab, false);
    let meddle = lab.tmp.path().join("meddle");
    git(lab.tmp.path(), &["clone", "-q", lab.origin().to_str().unwrap(), meddle.to_str().unwrap()]);
    git(&meddle, &["checkout", "-q", &head]);
    std::fs::write(meddle.join("foam/board/3.md"), card("ready", 3) + "x\n").unwrap();
    git(&meddle, &["commit", "-qam", "meddle"]);
    git(&meddle, &["push", "-q", "origin", &head]);
    let out = lab.reconcile(&["--pr"]);
    assert!(text(&out).contains("holds more than a reconcile"), "{}", text(&out));
    assert!(!lab.gh_log().contains("pr merge"), "{}", lab.gh_log());
    assert!(!lab.gh_log().contains("pr create"), "no duplicate while it is open: {}", lab.gh_log());
    assert_eq!(lab.commits(), 1);
}

#[test]
fn a_stale_reconcile_pr_is_closed_and_regenerated() {
    let lab = Lab::new("pending");
    open_reconcile_pr(&lab, false);
    git(&lab.repo(), &["commit", "-q", "--allow-empty", "-m", "main moves"]);
    git(&lab.repo(), &["push", "-q", "origin", "main"]);
    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(lab.gh_log().contains("pr close 41 --delete-branch"), "{}", lab.gh_log());
    assert!(lab.gh_log().contains("pr create --base main"), "{}", lab.gh_log());
    assert!(text(&out).contains("merged reconcile PR #9"), "{}", text(&out));
}

#[test]
fn a_repo_with_no_checks_lands_with_the_agents_marker() {
    let lab = Lab::new("none");
    std::fs::write(lab.repo().join("AGENTS.md"), "orch: allow-no-checks\n").unwrap();
    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("merged reconcile PR #9"), "{}", text(&out));
    assert_eq!(lab.commits(), 2);
}

#[test]
fn the_no_checks_grace_is_waited_once_under_the_lock() {
    let lab = Lab::new("none");
    std::fs::write(lab.repo().join("AGENTS.md"), "orch: allow-no-checks\n").unwrap();
    // A poll longer than the grace: one wait is two readings, then the merge reads once.
    let out = lab.reconcile_with(&["--pr"], "0.5", "1");
    assert!(text(&out).contains("merged reconcile PR #9"), "{}", text(&out));
    assert_eq!(lab.gh_log().matches("pr checks").count(), 3, "{}", lab.gh_log());
}

#[test]
fn a_repo_with_no_checks_and_no_marker_is_left_open_as_none() {
    let lab = Lab::new("none");
    let out = lab.reconcile_with_grace(&["--pr"], "30");
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("checks None; left open"), "{}", text(&out));
    assert_eq!(lab.gh_log().matches("pr checks").count(), 1, "nothing to wait for without the marker");
    assert_eq!(lab.commits(), 1);
}

#[test]
fn checks_registered_after_pr_creation_are_not_counted_as_none() {
    let lab = Lab::new("late");
    std::fs::write(lab.repo().join("AGENTS.md"), "orch: allow-no-checks\n").unwrap();
    let out = lab.reconcile_with_grace(&["--pr"], "30");
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("checks Pending; left open"), "{}", text(&out));
    assert_eq!(lab.gh_log().matches("pr checks").count(), 2, "{}", lab.gh_log());
    assert_eq!(lab.commits(), 1);
}

#[test]
fn a_pr_left_open_for_pending_checks_is_landed_by_the_next_run() {
    let lab = Lab::new("pending");
    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("left open for the next reconcile"), "{}", text(&out));
    assert_eq!(lab.commits(), 1, "not merged on pending checks");

    // gh now lists the open reconcile PR; the checks turn green.
    let head = std::fs::read_to_string(lab.stub().join("pr-9")).unwrap();
    let body = std::fs::read_to_string(lab.stub().join("pr-9.body")).unwrap();
    let open = serde_json::json!([{"number": 9, "headRefName": head.trim(), "isCrossRepository": false, "body": body}]);
    std::fs::write(lab.stub().join("open.json"), open.to_string()).unwrap();
    std::fs::write(lab.stub().join("checks"), "green").unwrap();

    let out = lab.reconcile(&["--pr"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("merged reconcile PR #9"), "{}", text(&out));
    assert!(text(&out).contains("unblocked\t4\t"), "{}", text(&out));
    assert_eq!(lab.commits(), 2);
    assert_eq!(lab.gh_log().matches("pr create").count(), 1, "one PR in total");
    assert!(lab.gh_log().contains("issue close 1 "), "{}", lab.gh_log());
}

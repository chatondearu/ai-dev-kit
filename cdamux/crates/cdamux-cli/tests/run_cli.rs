//! `cdamux run --repo R --issue N` through the binary (slice 5b of #679): a fixture repo with
//! a bare origin, a stub agent (shell script) and a `gh` stub. Loop cases (fix hop, cap,
//! merged mid-run, open-PR step) are also unit-tested in `run_issue.rs`; here the whole path
//! is walked, event log included.

use cdamux_core::hermetic::{write_exe, Command};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Output;

const CARD: &str = "---\ntitle: \"Card one\"\nstatus: ready\n---\n\n## Goal\n\nMake feature.txt.\n\n## Acceptance\n\n- [ ] feature.txt exists\n";
const ISSUE: &str = "card-1";
const BRANCH: &str = "feat/card-1-issue-card-1";

const GH_STUB: &str = r#"#!/usr/bin/env bash
root=@ROOT@
br=@BRANCH@
origin="$root/origin.git"
echo "$*" >>"$root/gh.log"
head() { git --git-dir="$origin" rev-parse "refs/heads/$br" 2>/dev/null || echo abc; }
case "$*" in
  *nameWithOwner*) echo o/r ;;
  *"issue view 12 "*state*) echo OPEN ;;
  *"issue view 13 "*state*) exit 1 ;;
  *"issue view 8 "*body*) echo '{"body":"Blocked by: #13"}' ;;
  *"issue view 20 "*body*) echo '{"title":"Waive","body":"orch: allow-no-verify"}' ;;
  *author_association*) echo "${GH_STUB_ASSOC:-NONE}" ;;
  *"issue view"*body*) echo '{"body":"Blocked by: #12"}' ;;
  *"pr list"*)
    if [ -n "${GH_STUB_STATE:-}" ]; then printf '[{"number":9,"state":"%s"}]' "$GH_STUB_STATE"
    elif [ -e "$root/pr-opened" ]; then echo '[{"number":7,"state":"OPEN"}]'
    else echo '[]'; fi ;;
  *"pr checks"*) echo '[{"name":"ci","state":"SUCCESS","bucket":"pass"}]' ;;
  *rebaseMergeAllowed*) echo true ;;
  *"pr diff"*--name-only*) git --git-dir="$origin" diff --name-only --no-renames "main...$br" 2>/dev/null ;;
  *"pr diff"*) ;;
  *"state,headRefOid"*) printf '{"state":"OPEN","headRefOid":"%s"}' "$(head)" ;;
  *headRefOid*) head ;;
  *baseRefName*) echo main ;;
  *headRefName*) echo "$br" ;;
  *isCrossRepository*) echo false ;;
  *"pr view"*mergeable*) echo '{"mergeable":"MERGEABLE","state":"OPEN"}' ;;
  *"pr merge"*)
    set -e
    gc="$root/gh-clone"; rm -rf "$gc"; git clone -q "$origin" "$gc"
    git -C "$gc" checkout -q -B tmp "origin/$br"
    git -C "$gc" -c user.email=t@t -c user.name=t rebase -q origin/main
    git -C "$gc" push -q origin tmp:main ;;
  *) exit 0 ;;
esac
"#;

const AGENT_STUB: &str = r#"#!/usr/bin/env bash
lab=@ROOT@
mkdir -p "$lab/prompts"
n=$(( $(ls "$lab/prompts" | wc -l) + 1 ))
cat >"$lab/prompts/$n"
file="${STUB_FILE:-feature.txt}"
case "$(cat "$lab/prompts/$n")" in
  *"Verdict file:"*)
    sed -n 's/^Verdict file: //p' "$lab/prompts/$n" | head -1 | while read -r f; do printf '%s\n' "${STUB_VERDICT:-approved}" >"$f"; done
    [ -z "${STUB_CARDS:-}" ] || printf '#### Cards\n- feature.txt: carded point\n'
    exit 0 ;;
  *"review requested changes"*)
    git -c user.email=t@t -c user.name=t commit -qm "fix: review" --allow-empty
    git push -q origin "HEAD:refs/heads/$STUB_PUSH"
    exit 0 ;;
  *"open a pull request"*)
    if [ -n "${STUB_PUSH:-}" ]; then
      git add -- "$file" && git -c user.email=t@t -c user.name=t commit -qm "feat: $file"
      git push -q origin "HEAD:refs/heads/$STUB_PUSH"
    fi
    touch "$lab/pr-opened"; exit 0 ;;
esac
if [ "$n" -le "${STUB_STEER:-0}" ]; then
  id=$(grep '"type":"task.create"' "$CDAMUX_HOME/log/events.jsonl" | head -1 | grep -o '"task":"[^"]*"' | head -1 | cut -d'"' -f4)
  if [ -n "${STUB_STEER_FILE:-}" ]; then
    mkdir -p "$lab/repo/.orch/run"
    echo "use the other API" >"$lab/repo/.orch/run/card-1.steer"
  else
    "$CDAMUX_BIN" task steer "$id" "use the other API"
  fi
  sleep 60
fi
[ -n "${STUB_SILENT:-}" ] && [ "$n" -eq 1 ] && sleep 60
if [ "$n" -ge "${STUB_FIX_AT:-1}" ]; then mkdir -p "$(dirname "$file")"; echo ok >"$file"; fi
exit 0
"#;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "init.defaultBranch=main"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

struct Lab {
    dir: tempfile::TempDir,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The stub's "PR" is a marker file: only the open-PR step (the helpers in real life) makes it.
        // The rest answers the pipeline from the bare origin: CI green, the PR's files and head,
        // and `pr merge` rebasing the branch onto main there, like GitHub.
        write_exe(&bin.join("gh"), &GH_STUB.replace("@ROOT@", &root.display().to_string()).replace("@BRANCH@", BRANCH));
        // Hop N writes STUB_FILE (feature.txt) only from hop STUB_FIX_AT on; the open-PR prompt makes
        // the "PR" (and, with STUB_PUSH, commits and pushes the file); a reviewer approves.
        // STUB_STEER=k: the first k hops write a steer for the run's task, then hang until the loop
        // stops them. STUB_SILENT=1: the first hop hangs with no output and no edit.
        write_exe(&bin.join("stub-agent"), &AGENT_STUB.replace("@ROOT@", &root.display().to_string()));
        std::fs::write(root.join("worker.md"), "Implement issue {{ISSUE}} ({{LANE}}) in {{WORKTREE}} on {{BRANCH}}.\nBoard: {{BOARD}}\n").unwrap();
        // The installed kit: a skill link in the Claude config dir, as `install.sh` writes it.
        let kanban = root.join("kit/skills/core/cda-kanban");
        std::fs::create_dir_all(kanban.join("scripts")).unwrap();
        std::fs::write(kanban.join("scripts/foam-board.sh"), "").unwrap();
        std::fs::create_dir_all(root.join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(&kanban, root.join(".claude/skills/cda-kanban")).unwrap();
        std::fs::write(root.join("reviewer.md"), "Review #{{ISSUE}} in {{WORKTREE}}.\nVerdict file: {{VERDICT_FILE}}\n").unwrap();

        let (origin, repo) = (root.join("origin.git"), root.join("repo"));
        git(root, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        std::fs::create_dir_all(repo.join("foam/board")).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("foam/board/card-1.md"), CARD).unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "init"]);
        git(&repo, &["branch", "-M", "main"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "main"]);
        git(&repo, &["fetch", "-q", "origin"]);
        git(&repo, &["remote", "set-head", "origin", "main"]);
        Lab { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    fn worktree(&self) -> PathBuf {
        self.root().join("repo/.orch/worktrees/card-1-issue-card-1")
    }

    fn cdamux(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!("{}:{}", self.root().join("bin").display(), std::env::var("PATH").unwrap_or_default());
        Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(args)
            .env("PATH", path)
            .env("HOME", self.root())
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("XDG_CONFIG_HOME", self.root().join("xdg"))
            .env("CDAMUX_HOME", self.home())
            .env("CDAMUX_BIN", env!("CARGO_BIN_EXE_cdamux"))
            .env("ORCH_AGENT", self.root().join("bin/stub-agent"))
            .env("ORCH_UNGUARDED", "1")
            .env("ORCH_MIN_FREE_GIB", "0")
            .env("ORCH_WORKER_PROMPT", self.root().join("worker.md"))
            .env("ORCH_REVIEWER_PROMPT", self.root().join("reviewer.md"))
            .env("ORCH_VERIFY", "test -f feature.txt")
            // The pipeline: no grounding agent unless a test asks, instant CI and mergeable
            // answers, no verify of a rebase, no board reconcile after the merge.
            .env("ORCH_GRAPH_VERIFY", "0")
            .env("ORCH_CI_POLL", "0.05")
            .env("ORCH_MERGEABLE_WAIT", "0")
            .env("ORCH_MERGE_REBASE_VERIFY", "none")
            .env("ORCH_BOARD_RECONCILE", "0")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    fn run(&self, env: &[(&str, &str)]) -> Output {
        self.cdamux(&["run", "--issue", ISSUE, "--repo", self.root().join("repo").to_str().unwrap()], env)
    }

    fn prompts(&self) -> Vec<String> {
        let dir = self.root().join("prompts");
        let mut names: Vec<_> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        names.sort();
        names.iter().map(|p| std::fs::read_to_string(p).unwrap()).collect()
    }

    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home().join("log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn kinds(&self) -> Vec<String> {
        self.events().iter().map(|e| e["type"].as_str().unwrap().to_string()).collect()
    }

    fn tasks_json(&self) -> String {
        let out = self.cdamux(&["proj", "tasks", "--json"], &[]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    }

    fn verify_classes(&self) -> Vec<String> {
        self.events().iter().filter(|e| e["type"] == "verify.end").map(|e| e["data"]["class"].as_str().unwrap().to_string()).collect()
    }

    fn agent_exit_classes(&self) -> Vec<String> {
        self.events().iter().filter(|e| e["type"] == "agent.exit").map(|e| e["data"]["class"].as_str().unwrap().to_string()).collect()
    }

    /// The same `proj tasks` comes back from the log alone once every cache is gone; returns it.
    fn fold_equals_caches(&self) -> String {
        let before = self.tasks_json();
        let rebuilt = self.cdamux(&["proj", "rebuild"], &[]);
        assert!(rebuilt.status.success(), "{}", text(&rebuilt.stderr));
        assert!(std::fs::read_dir(self.home().join("runs")).unwrap().flatten().count() >= 1, "the run JSON cache is a projection");
        for entry in std::fs::read_dir(self.home()).unwrap().flatten() {
            if entry.file_name() != "log" {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        assert_eq!(self.tasks_json(), before);
        before
    }
}

#[test]
fn a_fix_hop_and_the_open_pr_step_end_with_a_branch_a_green_verify_and_a_pr() {
    let lab = Lab::new();
    // Hop 1 writes nothing (verify fails), hop 2 writes feature.txt, hop 3 is the open-PR step.
    let out = lab.run(&[("STUB_FIX_AT", "2")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // The PR is opened and the pipeline goes on: the stub's PR has no file in the ADR-016
    // allowlist, so it ends in review and is not merged.
    assert!(text(&out.stdout).contains("done: PR #7 checks green, in-review"), "{}", text(&out.stdout));

    let git_ok = |args: &[&str]| Command::new("git").arg("-C").arg(lab.root().join("repo")).args(args).output().unwrap().status.success();
    assert!(git_ok(&["rev-parse", "--verify", "-q", BRANCH]), "the issue branch exists");
    assert!(lab.worktree().join("feature.txt").is_file());
    let prompts = lab.prompts();
    assert_eq!(prompts.len(), 3, "implement, fix, open-pr");
    assert!(prompts[0].starts_with("Implement issue card-1 (fast) in "), "{}", prompts[0]);
    assert!(prompts[1].contains("Previous verify output (failed)"), "the fix hop gets the retry prompt");
    // Outside the kit repo the board script is named by an absolute path that exists.
    let board = prompts[0].split("Board: ").nth(1).unwrap().lines().next().unwrap();
    assert!(Path::new(board).is_absolute() && Path::new(board).is_file(), "{board}");
    assert!(prompts[2].contains("git push origin HEAD:refs/heads/") && prompts[2].contains("gh pr create --title"), "{}", prompts[2]);

    // Events: the run, the hops, the verifies, the task.
    let kinds = lab.kinds();
    let count = |k: &str| kinds.iter().filter(|x| *x == k).count();
    // The run lock leaves its own events around the run.
    let run_kinds: Vec<&str> = kinds.iter().map(String::as_str).filter(|k| k.starts_with("run.")).collect();
    assert_eq!((run_kinds.first(), run_kinds.last()), (Some(&"run.start"), Some(&"run.end")));
    assert_eq!((count("agent.spawn"), count("verify.start"), count("verify.end")), (3, 2, 2));
    // The issue task and its review child (a small diff: skipped, no reviewer agent).
    assert!(count("task.create") == 2 && count("task.update") >= 2 && count("agent.exit") == 3, "{kinds:?}");
    assert_eq!(count("review.verdict"), 1, "{kinds:?}");
    let verify_classes: Vec<String> = lab.events().iter().filter(|e| e["type"] == "verify.end").map(|e| e["data"]["class"].as_str().unwrap().to_string()).collect();
    assert_eq!(verify_classes, ["product", "ok"]);

    let before = lab.fold_equals_caches();
    assert!(before.contains("\"done\"") && before.contains("card-1"), "{before}");
}

#[test]
fn a_run_without_a_board_script_is_refused_before_it_starts() {
    let lab = Lab::new();
    std::fs::remove_file(lab.root().join(".claude/skills/cda-kanban")).unwrap();
    let out = lab.run(&[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("foam-board.sh of the ai-dev-kit not found"), "{}", text(&out.stderr));
    assert!(!lab.worktree().exists() && lab.prompts().is_empty());
}

#[test]
fn a_host_lab_verify_failure_is_blocked_rc_5_and_never_retried() {
    let lab = Lab::new();
    let out = lab.run(&[("ORCH_VERIFY", "echo 'Cannot connect to the Docker daemon' >&2; exit 1")]);
    assert_eq!(out.status.code(), Some(5), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 1, "no fix hop, no open-PR step");
    assert_eq!(lab.verify_classes(), ["hostlab"]);
    assert_eq!(lab.agent_exit_classes(), ["ok"]);
    lab.fold_equals_caches();
}

#[test]
fn a_steer_is_consumed_once_and_the_agent_relaunches_with_a_correction() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_STEER", "1")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let prompts = lab.prompts();
    assert_eq!(prompts.len(), 3, "steered hop, relaunch, open-pr");
    assert!(prompts[1].contains("## Correction") && prompts[1].contains("use the other API"), "{}", prompts[1]);
    assert_eq!(lab.agent_exit_classes()[0], "steered");
    let kinds = lab.kinds();
    assert_eq!(kinds.iter().filter(|k| *k == "task.steer").count(), 1);
    assert_eq!(kinds.iter().filter(|k| *k == "task.steer.ack").count(), 1, "consumed once");
    lab.fold_equals_caches();
}

#[test]
fn a_second_steer_stops_the_run_with_rc_4() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_STEER", "2")]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("steered twice; parent decides"), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 2, "no open-PR step");
    assert_eq!(lab.agent_exit_classes(), ["steered", "steered"]);
    lab.fold_equals_caches();
}

#[test]
fn a_steer_file_relaunches_once_and_a_second_stops_the_run() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_STEER", "2"), ("STUB_STEER_FILE", "1")]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    let prompts = lab.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains("## Correction") && prompts[1].contains("use the other API"), "{}", prompts[1]);
    assert!(!lab.root().join("repo/.orch/run/card-1.steer").exists());
}

#[test]
fn an_open_blocker_holds_a_direct_run_and_starts_no_worker() {
    let lab = Lab::new();
    let repo = lab.root().join("repo");
    let out = lab.cdamux(&["run", "--issue", "7", "--repo", repo.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("holding #7: blocked by open #12"), "{}", text(&out.stderr));
    assert!(lab.prompts().is_empty() && !lab.kinds().iter().any(|k| k == "run.start"));
}

#[test]
fn an_unreachable_blocker_holds_a_direct_run_and_starts_no_worker() {
    let lab = Lab::new();
    let repo = lab.root().join("repo");
    let out = lab.cdamux(&["run", "--issue", "8", "--repo", repo.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("holding #8: blocker #13 not found"), "{}", text(&out.stderr));
    assert!(lab.prompts().is_empty() && !lab.kinds().iter().any(|k| k == "run.start"));
}

#[test]
fn a_silent_agent_is_stopped_at_the_threshold_with_rc_6() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_SILENT", "1"), ("ORCH_SILENT_GRAPH_SECS", "3")]);
    assert_eq!(out.status.code(), Some(6), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("silent implement 1/10"), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 1, "the next hop is skipped");
    assert_eq!(lab.agent_exit_classes(), ["silent"]);
    assert!(lab.verify_classes().is_empty(), "a silent agent is not verified");
    lab.fold_equals_caches();
}

#[test]
fn a_crashing_agent_is_infra_rc_4() {
    let lab = Lab::new();
    let crash = lab.root().join("bin/crash-agent");
    write_exe(&crash, "#!/usr/bin/env bash\ncat >/dev/null\nexit 3\n");
    let out = lab.run(&[("ORCH_AGENT", crash.to_str().unwrap())]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("blocked: infra: agent exited 3"), "{}", text(&out.stderr));
    assert_eq!(lab.agent_exit_classes(), ["infra"]);
}

#[test]
fn a_second_failed_verify_stops_with_rc_4_and_no_pr_step() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_FIX_AT", "99"), ("ORCH_MAX_ITER", "5")]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("blocked: quality: verify failed; parent decides the next tier"), "{}", text(&out.stderr));
    assert_eq!(lab.prompts().len(), 2, "one same-tier retry, then stop; no open-PR step");
    assert_eq!(lab.kinds().iter().rfind(|k| k.starts_with("run.")).map(String::as_str), Some("run.end"));
}

/// The first line of `git` in the bare origin.
fn origin_git(lab: &Lab, args: &[&str]) -> std::process::Output {
    Command::new("git").arg("--git-dir").arg(lab.root().join("origin.git")).args(args).output().unwrap()
}

fn verdicts(lab: &Lab) -> Vec<(String, u64)> {
    lab.events()
        .iter()
        .filter(|e| e["type"] == "review.verdict")
        .map(|e| (e["data"]["verdict"].as_str().unwrap().to_string(), e["data"]["pr"].as_u64().unwrap()))
        .collect()
}

#[test]
fn a_code_issue_ends_in_review_with_an_approved_verdict_and_no_merge() {
    let lab = Lab::new();
    // A threshold of 0 lines sends even this one-line diff to the independent reviewer.
    let out = lab.run(&[("STUB_PUSH", BRANCH), ("ORCH_REVIEW_MIN_LINES", "0")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("done: PR #7 checks green, in-review"), "{}", text(&out.stdout));
    assert_eq!(verdicts(&lab), [("approved".to_string(), 7)]);
    let prompts = lab.prompts();
    assert_eq!(prompts.len(), 3, "implement, open-pr, reviewer");
    assert!(prompts[2].contains("Verdict file: "), "{}", prompts[2]);
    let gh = std::fs::read_to_string(lab.root().join("gh.log")).unwrap();
    assert!(!gh.contains("pr merge"), "a code PR is never merged by the run:\n{gh}");
    assert!(!origin_git(&lab, &["cat-file", "-e", "main:feature.txt"]).status.success(), "main is untouched");
}

#[test]
fn a_docs_only_meta_issue_ends_merged_by_cdamux_merge() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_PUSH", BRANCH), ("STUB_FILE", "foam/board/done.md"), ("ORCH_VERIFY", "test -f foam/board/done.md")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("done: PR #7 merged (ADR-016 allowlist)"), "{}", text(&out.stdout));
    assert!(origin_git(&lab, &["cat-file", "-e", "main:foam/board/done.md"]).status.success(), "the PR landed on main");
    assert_eq!(verdicts(&lab), [("skipped".to_string(), 7)], "a small diff skips the reviewer, the event says so");
    assert_eq!(lab.prompts().len(), 2, "implement and open-pr: no reviewer agent");
    let merged = lab.events().iter().any(|e| e["type"] == "pr" && e["data"]["action"] == "merge" && e["data"]["ok"] == true);
    assert!(merged, "{:?}", lab.kinds());
}

#[test]
fn a_stale_merged_pr_of_the_branch_does_not_end_a_rerun() {
    let lab = Lab::new();
    // The stub's MERGED PR is not at the worktree head: an earlier run's PR.
    let out = lab.run(&[("GH_STUB_STATE", "MERGED")]);
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(1), "{all}");
    assert!(all.contains("no PR for branch") && !all.contains("merged by maintainer"), "{all}");
    assert!(!lab.prompts().is_empty(), "the agent ran: the stale PR did not end the run");
}

/// ADR-006: the marker of the issue body waives a missing verify command for insiders only.
#[test]
fn allow_no_verify_in_the_issue_body_counts_only_from_a_trusted_author() {
    // Without a command nothing runs, so the refused run has no `verify.end`.
    for (assoc, classes, refused) in [("MEMBER", &["ok"][..], false), ("NONE", &[], true)] {
        let lab = Lab::new();
        let repo = lab.root().join("repo");
        std::fs::write(repo.join("foam/board/20-card.md"), CARD).unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "card"]);
        git(&repo, &["push", "-q", "origin", "main"]);
        let out = lab.cdamux(&["run", "--issue", "20", "--repo", repo.to_str().unwrap()], &[("ORCH_VERIFY", ""), ("GH_STUB_ASSOC", assoc)]);
        let err = text(&out.stderr);
        assert_eq!(lab.verify_classes(), classes, "{assoc}: {err}");
        assert_eq!(err.contains("no verify command found"), refused, "{assoc}: {err}");
    }
}

/// The log the end message names for board cards is still there once the worktree is gone.
#[test]
fn the_log_of_points_to_card_outlives_a_force_clean() {
    let lab = Lab::new();
    let out = lab.run(&[("STUB_PUSH", BRANCH), ("ORCH_REVIEW_MIN_LINES", "0"), ("STUB_CARDS", "1"), ("ORCH_FORCE_CLEAN", "1")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let out = text(&out.stdout);
    let log = out.split("make board cards from `#### Cards` in ").nth(1).expect(&out).trim();
    assert!(!lab.worktree().exists(), "the run cleaned its worktree");
    assert!(std::fs::read_to_string(log).unwrap().contains("carded point"), "{log}");
}

/// Round 2: an unmet acceptance criterion is not cardable. The shipped prompt says so, and the
/// reviewer's `changes_requested` blocks even when it carded other points.
#[test]
fn an_unmet_criterion_still_blocks_the_second_round() {
    let lab = Lab::new();
    let prompt = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../skills/core/cda-dev/prompts/reviewer.md");
    let out = lab.run(&[
        ("STUB_PUSH", BRANCH),
        ("ORCH_REVIEW_MIN_LINES", "0"),
        ("ORCH_REVIEWER_PROMPT", prompt),
        ("STUB_VERDICT", "changes_requested"),
        ("STUB_CARDS", "1"),
    ]);
    let err = text(&out.stderr);
    assert_ne!(out.status.code(), Some(0), "{err}");
    let prompts = lab.prompts();
    let second = prompts.iter().find(|p| p.contains("**Review round: 2**")).expect(&err);
    let second = second.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(second.contains("data loss, a security hole or an unmet acceptance criterion → `changes_requested`"), "{second}");
    assert!(second.contains("None of the three is ever a card"), "{second}");
    assert!(!text(&out.stdout).contains("make board cards"), "{}", text(&out.stdout));
    let verdicts: Vec<_> = lab.events().iter().filter(|e| e["type"] == "review.verdict").map(|e| e["data"]["verdict"].clone()).collect();
    assert_eq!(verdicts, ["changes_requested", "changes_requested"], "{err}");
}

/// `ORCH_FORCE_CLEAN=1` is what a drained job's worker gets for `--force-clean`.
#[test]
fn force_clean_from_the_env_removes_the_worktree_of_a_done_run() {
    let lab = Lab::new();
    let out = lab.run(&[("ORCH_FORCE_CLEAN", "1")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(!lab.worktree().exists(), "{}", text(&out.stderr));
}

#[test]
fn run_tests_pass_inside_an_orch_session() {
    cdamux_core::hermetic::passes_inside_an_orch_session("run_tests_pass_inside_an_orch_session");
}

#[test]
fn dry_run_prints_the_resolved_plan_and_spawns_nothing() {
    let lab = Lab::new();
    let out = lab.cdamux(&["run", "--issue", ISSUE, "--repo", lab.root().join("repo").to_str().unwrap(), "--dry-run"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let so = text(&out.stdout);
    for want in [
        "branch: feat/card-1-issue-card-1",
        "client: stub-agent (override)",
        "tier: medium",
        "tier[reviewer]: large",
        "tier[verifier]: medium",
        "max_iter: 10",
        "verify: ",
        "spec_ref: .orch/brief.md",
        "lane: fast",
    ] {
        assert!(so.contains(want), "{want:?} missing from:\n{so}");
    }
    assert!(!lab.worktree().exists() && lab.prompts().is_empty() && lab.kinds().is_empty(), "a dry run writes nothing");
}

#[test]
fn dry_run_prints_a_claude_alias_resolved_to_an_older_model() {
    let lab = Lab::new();
    let claude = lab.root().join("bin/claude");
    write_exe(
        &claude,
        "#!/usr/bin/env bash\necho '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"claude-sonnet-5-5\"}'\n",
    );
    let repo = lab.root().join("repo");
    let dry = |extra: &[(&str, &str)]| {
        let mut env = vec![("ORCH_AGENT", claude.to_str().unwrap())];
        env.extend_from_slice(extra);
        let out = lab.cdamux(&["run", "--issue", ISSUE, "--repo", repo.to_str().unwrap(), "--dry-run"], &env);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    let so = dry(&[]);
    assert!(so.contains("model mismatch: `sonnet` resolved to claude-sonnet-5-5, the tier expects claude-sonnet-5-6"), "{so}");
    // A worker may run `--dry-run`, and `--agent` names any file: nothing is started for it.
    // A worker has an agent id, a run agent only the marker of its launch.
    for env in [("CDAMUX_AGENT_ID", "a-worker"), ("CDAMUX_AGENT_RUN", "1")] {
        let so = dry(&[env]);
        assert!(so.contains("not checked (a worker session starts no CLI)") && !so.contains("claude-sonnet-5-5"), "{env:?}: {so}");
    }
}

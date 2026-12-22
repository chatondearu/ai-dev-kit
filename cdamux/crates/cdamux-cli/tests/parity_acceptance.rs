//! Parity acceptance of epic #681 (PLAN-681 slice 13, ADR-033): one board lived through end to
//! end on a fixture repo (bare origin, stub agent, stateful `gh` stub), once through `cdamux`
//! and once through the bash shims. Frontier, queue and drain, grounding verifier, review by
//! diff class, CI, meta merge, board reconcile, pr-fix, gate-batch and the hand merge.

use cdamux_core::hermetic::{write_exe, Command};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

/// PR number = 100 + issue. A PR exists once `prs/<n>` holds its branch; `red-<n>` turns its
/// CI red; `merged` lists the merged ones. Heads, files and merges come from the bare origin.
const GH_STUB: &str = r#"#!/usr/bin/env bash
root=@ROOT@
origin="$root/origin.git"
echo "$*" >>"$root/gh.log"
n="$3"
br() { cat "$root/prs/$1"; }
oid() { git --git-dir="$origin" rev-parse "refs/heads/$(br "$1")"; }
st() { if grep -qx "$1" "$root/merged" 2>/dev/null; then echo MERGED; else echo OPEN; fi; }
case "$*" in
  "repo view"*rebaseMergeAllowed*) echo true ;;
  "repo view"*defaultBranchRef*) echo '{"nameWithOwner":"o/r","defaultBranchRef":{"name":"main"}}' ;;
  "repo view"*) echo o/r ;;
  "issue view 13 "*state*) echo OPEN ;;
  "issue view 12 "*body*) echo '{"title":"t","body":"Blocked by: #13"}' ;;
  "issue view"*labels*) echo '{"labels":[]}' ;;
  "issue view"*comments*) echo '{"comments":[]}' ;;
  "issue view"*body*) echo '{"title":"t","body":"Goal"}' ;;
  "pr list"*--head*)
    head=""; want=""
    while [ $# -gt 0 ]; do case "$1" in --head) head="$2" ;; --state) want="$2" ;; esac; shift; done
    for f in "$root"/prs/*; do
      [ -e "$f" ] && [ "$(cat "$f")" = "$head" ] || continue
      p="${f##*/}"
      [ "$want" != open ] || [ "$(st "$p")" = OPEN ] || continue
      printf '[{"number":%s,"state":"%s","headRefOid":"%s"}]' "$p" "$(st "$p")" "$(oid "$p")"; exit 0
    done
    echo '[]' ;;
  "pr list"*"--state merged"*)
    sep=""; printf '['
    for p in $(cat "$root/merged" 2>/dev/null); do
      printf '%s{"number":%s,"headRefName":"%s","baseRefName":"main","mergedAt":"2099-01-01T00:00:00Z","closingIssuesReferences":[]}' "$sep" "$p" "$(br "$p")"
      sep=,
    done
    echo ']' ;;
  "pr list"*) echo '[]' ;;
  "pr create"*)
    while [ $# -gt 0 ]; do case "$1" in --head) head="$2" ;; esac; shift; done
    p=$((200 + $(ls "$root/prs" | wc -l)))
    echo "$head" >"$root/prs/$p"; echo "https://github.com/o/r/pull/$p" ;;
  "pr view"*headRefName,headRefOid,isCrossRepository,state*)
    printf '{"headRefName":"%s","headRefOid":"%s","isCrossRepository":false,"state":"%s"}' "$(br "$n")" "$(oid "$n")" "$(st "$n")" ;;
  "pr view"*headRefName,headRefOid*) echo "$(br "$n") $(oid "$n")" ;;
  "pr view"*state,headRefOid*) printf '{"state":"%s","headRefOid":"%s"}' "$(st "$n")" "$(oid "$n")" ;;
  "pr view"*mergeable*) printf '{"mergeable":"MERGEABLE","state":"%s"}' "$(st "$n")" ;;
  "pr view"*reviews*) echo '{"reviews":[],"comments":[],"commits":[{"committedDate":"2026-01-01T00:00:00Z"}]}' ;;
  "pr view"*"--json comments"*) echo '{"comments":[]}' ;;
  "pr view"*baseRefName*) echo main ;;
  "pr view"*isCrossRepository*) echo false ;;
  "pr view"*headRefOid*) oid "$n" ;;
  "pr view"*headRefName*) br "$n" ;;
  "api graphql"*) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}' ;;
  "pr checks"*)
    if [ -e "$root/red-$n" ]; then echo '[{"name":"ci","state":"FAILURE","bucket":"fail"}]'; exit 1; fi
    echo '[{"name":"ci","state":"SUCCESS","bucket":"pass"}]' ;;
  "pr diff"*--name-only*) git --git-dir="$origin" diff --name-only --no-renames "main...$(br "$n")" ;;
  "pr checkout"*) git fetch -q origin "$(br "$n")" && git checkout -q "$(br "$n")" && git config --worktree core.bare false ;;
  "pr merge"*)
    set -e
    gc="$root/gh-clone"; rm -rf "$gc"; git clone -q "$origin" "$gc"
    git -C "$gc" checkout -q -B tmp "origin/$(br "$n")"
    git -C "$gc" -c user.email=t@t -c user.name=t rebase -q origin/main
    git -C "$gc" push -q origin tmp:main
    echo "$n" >>"$root/merged" ;;
  *) exit 0 ;;
esac
"#;

/// One script for every role, told apart by its prompt. Issue 10 is a code change (a risk
/// path), issue 11 a foam-only one; both move their own card to `in-review`.
const AGENT_STUB: &str = r#"#!/usr/bin/env bash
lab=@ROOT@
prompt="$(cat)"
commit() { git -c user.email=t@t -c user.name=t commit -qm "$1"; }
case "$prompt" in
  *"Verdict file:"*)
    echo review >>"$lab/roles"
    echo approved >"$(printf '%s\n' "$prompt" | sed -n 's/^Verdict file: //p' | head -1)" ;;
  "GROUNDING "*) echo grounding >>"$lab/roles"; mkdir -p .orch; echo grounded >.orch/verifier-ok ;;
  "PRFIX "*)
    echo pr-fix >>"$lab/roles"
    echo 'echo fixed' >>scripts/feature.sh; git add scripts; commit "fix: ci"
    mkdir -p .orch; echo "CI fixed" >.orch/pr-fix-summary.md
    rm -f "$lab/red-110" ;;
  *"open a pull request"*)
    echo open-pr >>"$lab/roles"
    br="$(git branch --show-current)"; issue="${br#feat/}"; issue="${issue%%-*}"
    git add foam; [ ! -d scripts ] || git add scripts
    commit "feat: issue $issue"
    git push -q origin "HEAD:refs/heads/$br"
    echo "$br" >"$lab/prs/$((100 + issue))" ;;
  "Implement issue "*)
    echo implement >>"$lab/roles"
    issue="${prompt#Implement issue }"; issue="${issue%% *}"
    if [ "$issue" = 10 ]; then mkdir -p scripts; echo 'echo ten' >scripts/feature.sh
    else mkdir -p foam/research; echo note >foam/research/note.md; fi
    card="foam/board/$issue-card.md"
    sed 's/^status: ready$/status: in-review/' "$card" >"$card.tmp" && mv "$card.tmp" "$card" ;;
esac
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Entry {
    Cdamux,
    Shim,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "init.defaultBranch=main"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn kit(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(path)
}

fn all(o: &Output) -> String {
    format!("{}\n--- stderr\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

struct Lab {
    _tmp: tempfile::TempDir,
    /// Canonical: a macOS temp dir is a symlink.
    root: PathBuf,
    entry: Entry,
}

impl Lab {
    fn new(entry: Entry) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for d in ["bin", "prs", "repo/foam/board"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let here = root.display().to_string();
        write_exe(&root.join("bin/gh"), &GH_STUB.replace("@ROOT@", &here));
        write_exe(&root.join("bin/stub-agent"), &AGENT_STUB.replace("@ROOT@", &here));
        for (name, text) in [
            ("worker.md", "Implement issue {{ISSUE}} in {{WORKTREE}} on {{BRANCH}}.\n"),
            ("reviewer.md", "Review #{{ISSUE}}.\nVerdict file: {{VERDICT_FILE}}\n"),
            ("verifier.md", "GROUNDING {{ISSUE}}\n"),
            ("pr-fix.md", "PRFIX {{PR}} on {{HEAD_REF}}\n"),
        ] {
            std::fs::write(root.join(name), text).unwrap();
        }
        let (origin, repo) = (root.join("origin.git"), root.join("repo"));
        git(&root, &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "t@t"]);
        git(&repo, &["config", "user.name", "t"]);
        git(&repo, &["config", "extensions.worktreeConfig", "true"]);
        for (issue, priority) in [(10, "P2"), (11, "P1"), (12, "P0")] {
            let card = format!("---\ntitle: \"card {issue}\"\nstatus: ready\npriority: {priority}\nupdated: 2026-01-01\ngithub_issue: {issue}\n---\n\n## Goal\n\nx\n\n## Acceptance\n\n- [ ] y\n");
            std::fs::write(repo.join(format!("foam/board/{issue}-card.md")), card).unwrap();
        }
        std::fs::write(repo.join(".gitignore"), ".orch/\n").unwrap();
        std::fs::create_dir_all(repo.join("scripts")).unwrap();
        std::fs::write(repo.join("scripts/verify.sh"), "test ! -f BROKEN\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "init"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "main"]);
        git(&repo, &["fetch", "-q", "origin"]);
        git(&repo, &["remote", "set-head", "origin", "main"]);
        // The worker helpers talk https / ssh only: serve the bare origin over a local "ssh".
        git(&repo, &["remote", "set-url", "origin", &format!("ssh://git@fixture{}", origin.display())]);
        write_exe(&root.join("bin/ssh"), "#!/usr/bin/env bash\n[ \"$1\" != -G ] || exit 1\nexec sh -c \"${!#}\"\n");
        std::fs::write(root.join(".gitconfig"), format!("[core]\n\tsshCommand = {here}/bin/ssh\n")).unwrap();
        Lab { _tmp: tmp, root, entry }
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn command(&self, program: &str) -> std::process::Command {
        let path = format!("{}:{}", self.root.join("bin").display(), std::env::var("PATH").unwrap_or_default());
        let mut c = Command::new(program);
        c.current_dir(&self.root)
            .env("PATH", path)
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("xdg"))
            .env("CDAMUX_HOME", self.root.join("home"))
            .env("CDAMUX_BIN", env!("CARGO_BIN_EXE_cdamux"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("ORCH_AGENT", self.root.join("bin/stub-agent"))
            .env("ORCH_FOAM_BOARD", kit("skills/core/cda-kanban/scripts/foam-board.sh"))
            .env("ORCH_UNGUARDED", "1")
            .env("ORCH_MIN_FREE_GIB", "0")
            // Allowlisted: pr-fix verifies untrusted PR code.
            .env("ORCH_VERIFY", "bash scripts/verify.sh")
            .env("ORCH_WORKER_PROMPT", self.root.join("worker.md"))
            .env("ORCH_REVIEWER_PROMPT", self.root.join("reviewer.md"))
            .env("ORCH_VERIFIER_PROMPT", self.root.join("verifier.md"))
            .env("ORCH_PR_FIX_PROMPT", self.root.join("pr-fix.md"))
            .env("ORCH_CI_POLL", "0.05")
            .env("ORCH_CI_TIMEOUT", "20")
            .env("ORCH_MERGEABLE_WAIT", "0")
            .env("ORCH_MERGE_REBASE_VERIFY", "none")
            .env("ORCH_QUEUE_POLL_SECS", "0.05")
            // Hard bound of a hung stub agent (ADR-033 decision 9).
            .env("ORCH_SILENT_GRAPH_SECS", "60")
            .env_remove("CDAMUX_AGENT_ID")
            .env_remove("GH_REPO");
        c
    }

    /// The same step through the binary or through the old script.
    fn run(&self, cdamux: &[&str], script: &str, old: &[&str]) -> Output {
        let repo = self.repo().display().to_string();
        let fill = |a: &[&str]| a.iter().map(|s| if *s == "REPO" { repo.clone() } else { s.to_string() }).collect::<Vec<_>>();
        match self.entry {
            Entry::Cdamux => self.command(env!("CARGO_BIN_EXE_cdamux")).args(fill(cdamux)).output().unwrap(),
            Entry::Shim => self
                .command("bash")
                .arg(kit("skills/core/cda-dev/scripts").join(script))
                .args(fill(old))
                .output()
                .unwrap(),
        }
    }

    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.join("home/log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn verdicts(&self) -> Vec<(String, u64)> {
        self.events()
            .iter()
            .filter(|e| e["type"] == "review.verdict")
            .map(|e| (e["data"]["verdict"].as_str().unwrap().to_string(), e["data"]["pr"].as_u64().unwrap()))
            .collect()
    }

    fn roles(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("roles")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn merged(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("merged")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn on_main(&self, path: &str) -> String {
        git(&self.root.join("origin.git"), &["show", &format!("main:{path}")])
    }

    /// The run lock as `orch.sh` takes it (`lib/lock.sh`), held until the child is killed.
    fn bash_holder(&self) -> std::process::Child {
        let mut child = self
            .command("bash")
            .args(["-c", "source \"$1\"; ORCH_REPO=\"$2\"; ORCH_RUN_ID=holder; orch_acquire_lock; echo ok; exec sleep 60", "_"])
            .arg(kit("skills/core/cda-dev/scripts/lib/lock.sh"))
            .arg(self.repo())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "ok", "the holder did not take the lock");
        child
    }
}

fn lifecycle(entry: Entry) {
    let lab = Lab::new(entry);

    // Frontier: #12 (highest priority) waits for its open blocker, in a tick and in a direct run.
    let out = lab.run(&["run", "--watch", "--once", "--dry-run", "--repo", "REPO"], "orch-auto.sh", &["--repo", "REPO", "--dry-run"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(all(&out).contains("skip #12 (blocked by open #13)"), "{}", all(&out));
    let out = lab.run(&["run", "--repo", "REPO", "--issue", "12"], "orch.sh", &["--repo", "REPO", "--mode", "ready-pickup", "--issue", "12"]);
    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(all(&out).contains("holding #12: blocked by open #13"), "{}", all(&out));
    assert!(lab.roles().is_empty(), "no worker for a held issue");

    // Queue: the meta issue waits behind the lock, then the drain runs it to a merged PR:
    // grounding verifier, review skipped by diff class, CI, meta merge, board reconcile.
    let mut holder = lab.bash_holder();
    let out = lab.run(&["run", "--queue", "--repo", "REPO", "--issue", "11"], "orch-lock-retry.sh", &["--repo", "REPO", "--mode", "ready-pickup", "--issue", "11"]);
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(all(&out).contains("queued for run holder"), "{}", all(&out));
    assert!(lab.roles().is_empty(), "queued, not run");
    let out = lab.run(&["run", "drain", "--repo", "REPO"], "orch.sh", &["--repo", "REPO", "--mode", "drain"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(all(&out).contains("summary #11 done"), "{}", all(&out));
    assert_eq!(lab.roles(), ["implement", "open-pr", "grounding"], "{}", all(&out));
    assert_eq!(lab.verdicts(), [("skipped".to_string(), 111)]);
    assert_eq!(lab.merged().first().map(String::as_str), Some("111"), "{}", all(&out));
    assert_eq!(lab.on_main("foam/research/note.md"), "note");
    assert!(lab.on_main("foam/board/11-card.md").contains("status: done"), "reconciled: {}", all(&out));
    assert_eq!(lab.merged().len(), 2, "the meta PR, then the reconcile PR");

    // A code issue: risk path, so an independent reviewer; green CI; in review, never merged.
    let out = lab.run(&["run", "--repo", "REPO", "--issue", "10"], "orch.sh", &["--repo", "REPO", "--mode", "ready-pickup", "--issue", "10"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(all(&out).contains("done: PR #110 checks green, in-review"), "{}", all(&out));
    assert_eq!(lab.roles()[3..], ["implement", "open-pr", "grounding", "review"]);
    assert_eq!(lab.verdicts()[1..], [("approved".to_string(), 110)]);
    assert_eq!(lab.merged().len(), 2, "a code PR is not merged by the run");

    // pr-fix on red CI: one fix pushed to the PR branch, still not merged. The worktree of
    // the issue holds that branch, so it is cleaned first.
    let out = lab.run(&["run", "cleanup", "--repo", "REPO", "--apply"], "orch-cleanup.sh", &["--repo", "REPO", "--apply"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    std::fs::write(lab.root.join("red-110"), "").unwrap();
    let out = lab.run(&["run", "--mode", "pr-fix", "--pr", "110", "--repo", "REPO"], "orch.sh", &["--repo", "REPO", "--mode", "pr-fix", "--pr", "110"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(all(&out).contains("done: PR 110 fix pushed"), "{}", all(&out));
    let fixed = git(&lab.root.join("origin.git"), &["show", "feat/10-issue-10:scripts/feature.sh"]);
    assert!(fixed.contains("echo fixed"), "{fixed}");
    assert_eq!(lab.merged().len(), 2, "pr-fix never merges");

    // gate-batch: two open PRs, one gate on an integration branch, main untouched.
    let repo = lab.repo();
    git(&repo, &["checkout", "-q", "-b", "feat/hand", "origin/main"]);
    std::fs::write(repo.join("hand.txt"), "hand").unwrap();
    git(&repo, &["add", "hand.txt"]);
    git(&repo, &["commit", "-qm", "hand"]);
    git(&repo, &["push", "-q", lab.root.join("origin.git").to_str().unwrap(), "feat/hand"]);
    git(&repo, &["checkout", "-q", "main"]);
    std::fs::write(lab.root.join("prs/120"), "feat/hand\n").unwrap();
    let main = git(&lab.root.join("origin.git"), &["rev-parse", "main"]);
    let out = lab.run(&["run", "gate-batch", "--repo", "REPO", "110", "120"], "orch.sh", &["--repo", "REPO", "--gate-batch", "110", "120"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(all(&out).contains("verdict PR #110 pass") && all(&out).contains("verdict PR #120 pass"), "{}", all(&out));
    assert_eq!(git(&lab.root.join("origin.git"), &["rev-parse", "main"]), main);

    // The maintainer's hand merge of the code PR, then the board follows.
    let out = lab.run(&["merge", "--repo", "REPO", "--allow-paths", "any", "110"], "merge-lock.sh", &["--repo", "REPO", "merge", "110"]);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(lab.merged().contains(&"110".to_string()), "{}", all(&out));
    assert!(lab.on_main("foam/board/10-card.md").contains("status: done"), "reconciled: {}", all(&out));
    assert!(lab.on_main("foam/board/12-card.md").contains("status: ready"), "the held card never moved");
}

#[test]
fn the_board_lives_through_cdamux() {
    lifecycle(Entry::Cdamux);
}

#[test]
fn the_board_lives_through_the_shims() {
    lifecycle(Entry::Shim);
}

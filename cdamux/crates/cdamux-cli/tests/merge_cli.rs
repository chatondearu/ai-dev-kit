//! `cdamux merge` end to end (PLAN-680 slice 3): the cases of the four bash tests
//! (`test_meta_merge.sh`, `test_merge_lock_rebase.sh`, `test_merge_lock_reconcile.sh`,
//! `test_merge_freshness.sh`, merge side) against a bare origin and a `gh` stub that really
//! rebase-merges into it, plus a table of exit codes and refusal text. The default branch is `develop`, never assumed main.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

#[path = "common/run_lock.rs"]
mod run_lock;

const GIT_ENV: [(&str, &str); 4] =
    [("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@t")];

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).envs(GIT_ENV).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn have(bin: &str) -> bool {
    Command::new("sh").args(["-c", &format!("command -v {bin}")]).output().is_ok_and(|o| o.status.success())
}

/// A `gh` that serves PR metadata from the bare origin. `pr merge --rebase --match-head-commit
/// SHA` refuses a different remote head, then rebases the branch onto origin/<base> and pushes
/// it there, like GitHub; overlapping merges are recorded in `overlap`. Files in the stub dir
/// switch behaviours: rebase-off, ci-red, ci-pending, ci-none, ci-unreported (real gh on a PR
/// without checks), fork, merge-fail (stderr text), `unknown`
/// (count of UNKNOWN answers), `lag` + `stale` (headRefOid answers).
fn gh_stub(origin: &Path, stub: &Path) -> String {
    let (o, s) = (origin.display(), stub.display());
    format!(
        r#"#!/usr/bin/env bash
echo "$*" >>"{s}/gh.log"
echo "[${{GH_REPO:-}}] $(pwd -P)" >>"{s}/gh.env"
base="$(cat "{s}/base")"
case "$*" in
  *rebaseMergeAllowed*) [ -e "{s}/rebase-off" ] && echo false || echo true ;;
  *"pr checks"*)
    if [ -e "{s}/ci-red" ]; then echo '[{{"name":"ci","state":"FAILURE","bucket":"fail"}}]'
    elif [ -e "{s}/ci-pending" ]; then echo '[{{"name":"ci","state":"PENDING","bucket":"pending"}}]'
    elif [ -e "{s}/ci-none" ]; then echo '[]'
    elif [ -e "{s}/ci-skipped" ]; then echo '[{{"name":"ci","state":"SUCCESS","bucket":"pass"}},{{"name":"docs","state":"SKIPPED","bucket":"skipping"}},{{"name":"lint","state":"NEUTRAL","bucket":"skipping"}}]'
    elif [ -e "{s}/ci-unreported" ]; then echo "no checks reported on the 'x' branch" >&2; exit 1
    else echo '[{{"name":"ci","state":"SUCCESS","bucket":"pass"}}]'; fi ;;
  *"pr diff"*--name-only*)
    if [ -n "${{GH_STUB_PR_FILES:-}}" ]; then printf '%s\n' "$GH_STUB_PR_FILES"
    else git --git-dir="{o}" diff --name-only --no-renames "$base...$(cat "{s}/pr-$3")"; fi ;;
  *"pr diff"*) ;;
  *"pr view"*state,title*)
    cross=false; [ -e "{s}/fork" ] && cross=true
    echo "{{\"headRefName\":\"$(cat "{s}/pr-$3")\",\"baseRefName\":\"$base\",\"isCrossRepository\":$cross,\"state\":\"OPEN\",\"title\":\"t\"}}" ;;
  *"pr view"*baseRefName*) echo "$base" ;;
  *"pr view"*headRefName*) cat "{s}/pr-$3" ;;
  *"pr view"*headRefOid*)
    n="$(cat "{s}/lag" 2>/dev/null || echo 0)"
    if [ "$n" -gt 0 ]; then echo $((n - 1)) >"{s}/lag"; cat "{s}/stale"
    else git --git-dir="{o}" rev-parse "refs/heads/$(cat "{s}/pr-$3")"; fi ;;
  *"pr view"*isCrossRepository*) [ -e "{s}/fork" ] && echo true || echo false ;;
  *"pr view"*"--json state -q"*) echo OPEN ;;
  *"pr view"*)
    n="$(cat "{s}/unknown" 2>/dev/null || echo 0)"
    if [ "$n" -gt 0 ]; then echo $((n - 1)) >"{s}/unknown"; echo '{{"mergeable":"UNKNOWN","state":"OPEN"}}'
    else echo '{{"mergeable":"MERGEABLE","state":"OPEN"}}'; fi ;;
  *"pr merge"*)
    if [ -e "{s}/merge-fail" ]; then cat "{s}/merge-fail" >&2; exit 1; fi
    set -e
    pr="$3"; br="$(cat "{s}/pr-$pr")"; sha="${{@: -1}}"
    mkdir "{s}/merging" 2>/dev/null || echo "$pr" >>"{s}/overlap"
    sleep 1
    gc="{s}/gh-clone-$pr"
    rm -rf "$gc"; git clone -q "{o}" "$gc"
    [ "$(git -C "$gc" rev-parse "origin/$br")" = "$sha" ] || {{ echo "head moved" >&2; rmdir "{s}/merging"; exit 1; }}
    git -C "$gc" checkout -q -B tmp "origin/$br"
    git -C "$gc" rebase -q "origin/$base"
    git -C "$gc" push -q origin "tmp:$base"
    rmdir "{s}/merging" 2>/dev/null || true
    ;;
  *) exit 0 ;;
esac
"#
    )
}

struct Lab {
    tmp: tempfile::TempDir,
}

struct Ran {
    rc: i32,
    out: String,
}

impl Lab {
    fn new() -> Self {
        let lab = Lab { tmp: tempfile::tempdir().unwrap() };
        let (origin, repo, sib) = (lab.origin(), lab.repo(), lab.sib());
        for d in [lab.stub(), lab.home(), lab.tmp.path().join("cwd")] {
            std::fs::create_dir_all(d).unwrap();
        }
        git(lab.tmp.path(), &["init", "-q", "--bare", "-b", "develop", origin.to_str().unwrap()]);
        git(lab.tmp.path(), &["init", "-q", "-b", "develop", repo.to_str().unwrap()]);
        std::fs::write(repo.join("README"), "init\n").unwrap();
        git(&repo, &["add", "README"]);
        git(&repo, &["commit", "-qm", "init"]);
        git(&repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "develop"]);
        git(lab.tmp.path(), &["clone", "-q", origin.to_str().unwrap(), sib.to_str().unwrap()]);
        std::fs::write(lab.stub().join("base"), "develop").unwrap();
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
    fn sib(&self) -> PathBuf {
        self.tmp.path().join("sibling")
    }
    fn stub(&self) -> PathBuf {
        self.tmp.path().join("stub")
    }
    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    /// A sibling PR lands on origin/develop (the local checkout never pulls it).
    fn sibling_push(&self, file: &str, content: &str) {
        let sib = self.sib();
        git(&sib, &["checkout", "-q", "develop"]);
        git(&sib, &["pull", "-q", "--rebase", "origin", "develop"]);
        write(&sib, file, content);
        git(&sib, &["add", file]);
        git(&sib, &["commit", "-qm", &format!("sibling {file}")]);
        git(&sib, &["push", "-q", "origin", "develop"]);
    }

    /// PR `n` opened from origin/develop, one commit per file.
    fn pr_branch(&self, n: u32, branch: &str, files: &[(&str, &str)]) {
        let sib = self.sib();
        git(&sib, &["fetch", "-q", "origin", "develop"]);
        git(&sib, &["checkout", "-q", "-B", branch, "origin/develop"]);
        for (file, content) in files {
            write(&sib, file, content);
            git(&sib, &["add", file]);
            git(&sib, &["commit", "-qm", &format!("pr {file}")]);
        }
        git(&sib, &["push", "-q", "origin", branch]);
        git(&sib, &["checkout", "-q", "develop"]);
        std::fs::write(self.stub().join(format!("pr-{n}")), branch).unwrap();
    }

    fn remote_head(&self, branch: &str) -> String {
        git(&self.origin(), &["rev-parse", &format!("refs/heads/{branch}")])
    }

    fn flag(&self, name: &str) {
        std::fs::write(self.stub().join(name), "x\n").unwrap();
    }
    fn unflag(&self, name: &str) {
        let _ = std::fs::remove_file(self.stub().join(name));
    }
    fn set(&self, name: &str, v: &str) {
        std::fs::write(self.stub().join(name), format!("{v}\n")).unwrap();
    }

    fn gh_log(&self) -> String {
        std::fs::read_to_string(self.stub().join("gh.log")).unwrap_or_default()
    }
    fn clear_gh_log(&self) {
        std::fs::write(self.stub().join("gh.log"), "").unwrap();
    }
    fn merged_by_gh(&self) -> bool {
        self.gh_log().contains("pr merge")
    }

    fn command(&self, args: &[&str]) -> std::process::Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cdamux"));
        c.arg("merge").args(args).current_dir(self.tmp.path().join("cwd")).envs(GIT_ENV);
        let path = format!("{}:{}", self.stub().display(), std::env::var("PATH").unwrap_or_default());
        c.env("PATH", path)
            .env("CDAMUX_HOME", self.home().join("cdamux"))
            .env("HOME", self.home())
            .env("ORCH_MERGEABLE_WAIT", "0")
            .env("ORCH_CI_NO_CHECKS_GRACE", "0")
            .env("ORCH_MERGE_REBASE_WAIT", "3")
            .env("ORCH_MERGE_REBASE_VERIFY", "none")
            .env("ORCH_MERGE_LOCK_WAIT", "3")
            .env("ORCH_BOARD_RECONCILE", "0")
            .env("ORCH_PROGRESS", "0");
        for k in ["ORCH_RUN_ID", "ORCH_ALLOW_NO_CHECKS", "ORCH_FOAM_BOARD", "ORCH_ROOT", "ORCH_VERIFY", "GH_REPO", "GH_STUB_PR_FILES"] {
            c.env_remove(k);
        }
        c
    }

    /// [`Lab::merge_raw`]; for `--allow-paths any` a PR with no recorded review is approved
    /// first, so a test of something else does not stop at the verdict gate.
    fn merge_with(&self, n: u32, extra: &[&str], env: &[(&str, &str)]) -> Ran {
        if extra.contains(&"any") && !self.events("review.verdict").iter().any(|e| e["data"]["pr"] == n) {
            let branch = std::fs::read_to_string(self.stub().join(format!("pr-{n}"))).unwrap();
            self.approve(n, branch.trim());
        }
        self.merge_raw(n, extra, env)
    }

    fn state_agent(&self, id: &str, role: &str) {
        let json = format!(r#"{{"id":"{id}","role":"{role}"}}"#);
        let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(["state", "set", "agents", id, &json])
            .env("CDAMUX_HOME", self.home().join("cdamux"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// `cdamux run --mode review --pr n` with a stub reviewer that answers `verdict`.
    fn review(&self, n: u32, verdict: &str) -> Ran {
        self.review_with(n, verdict, &[])
    }

    /// [`Lab::review`] with extra env. The stub is a `claude` that records its arguments, cwd,
    /// settings, prompt and the diff it was handed.
    fn review_with(&self, n: u32, verdict: &str, env: &[(&str, &str)]) -> Ran {
        let agent = self.stub().join("bin/claude");
        std::fs::create_dir_all(agent.parent().unwrap()).unwrap();
        let body = format!(
            r#"#!/usr/bin/env bash
s='{s}'
prompt="$(cat)"
f="$(printf '%s\n' "$prompt" | sed -n 's/^Verdict file: //p' | head -1)"
echo run >>"$s/reviewer-runs"
printf '%s\n' "$@" >"$s/reviewer-args"
printf '%s\n' "$prompt" >"$s/reviewer-prompt"
pwd -P >"$s/reviewer-cwd"
prev=; for a in "$@"; do [ "$prev" = --settings ] && cp "$a" "$s/reviewer-settings"; prev="$a"; done
cp diff.patch "$s/reviewer-diff" 2>/dev/null
echo '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"findings of the stub"}}]}}}}'
[ -z "${{STUB_CARDS:-}}" ] || echo '#### Cards'
printf '%s\n' "$STUB_VERDICT" >"$f"
exit "${{STUB_RC:-0}}"
"#,
            s = self.stub().display()
        );
        cdamux_core::hermetic::write_exe(&agent, &body);
        let config = self.home().join(".claude");
        std::fs::create_dir_all(&config).unwrap();
        let repo = std::fs::canonicalize(self.repo()).unwrap().display().to_string();
        let trusted = serde_json::json!({"projects": {repo: {"hasTrustDialogAccepted": true}}});
        std::fs::write(config.join(".claude.json"), trusted.to_string()).unwrap();
        let template = self.stub().join("reviewer.md");
        std::fs::write(&template, "Review #{{ISSUE}} in {{WORKTREE}}.\nReview round: {{ROUND}}\nVerdict file: {{VERDICT_FILE}}\n").unwrap();
        let path = format!("{}:{}", self.stub().display(), std::env::var("PATH").unwrap_or_default());
        let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
            .args(["run", "--mode", "review", "--pr", &n.to_string(), "--repo"])
            .arg(self.repo())
            .args(["--agent", agent.to_str().unwrap()])
            .current_dir(self.tmp.path().join("cwd"))
            .envs(GIT_ENV)
            .env("PATH", path)
            .env("CDAMUX_HOME", self.home().join("cdamux"))
            .env("HOME", self.home())
            .env("CLAUDE_CONFIG_DIR", &config)
            .env("ORCH_UNGUARDED", "1")
            .env("ORCH_REVIEWER_PROMPT", &template)
            .env("STUB_VERDICT", verdict)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        Ran {
            rc: out.status.code().unwrap_or(-1),
            out: format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout)),
        }
    }

    fn reviewer_runs(&self) -> usize {
        std::fs::read_to_string(self.stub().join("reviewer-runs")).map_or(0, |t| t.lines().count())
    }

    /// `cdamux merge <repo> <n> <extra>` with extra env.
    fn merge_raw(&self, n: u32, extra: &[&str], env: &[(&str, &str)]) -> Ran {
        self.clear_gh_log();
        let repo = self.repo();
        let n = n.to_string();
        let mut args = vec![repo.to_str().unwrap(), n.as_str()];
        args.extend_from_slice(extra);
        let out = self.command(&args).envs(env.iter().copied()).output().unwrap();
        Ran {
            rc: out.status.code().unwrap_or(-1),
            out: format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout)),
        }
    }

    /// A code PR: anything goes, the allowlist is not under test.
    fn merge(&self, n: u32) -> Ran {
        self.merge_with(n, &["--allow-paths", "any"], &[])
    }

    fn assert_no_temp_worktree(&self, label: &str) {
        let list = git(&self.repo(), &["worktree", "list"]);
        assert_eq!(list.lines().count(), 1, "{label}: no worktree left registered: {list}");
        let left: Vec<_> = std::fs::read_dir(self.repo().join(".orch"))
            .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("merge-rebase.")).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{label}: temp dir removed: {left:?}");
    }

    fn develop_has(&self, file: &str) -> bool {
        Command::new("git")
            .args(["cat-file", "-e", &format!("develop:{file}")])
            .current_dir(self.origin())
            .status()
            .unwrap()
            .success()
    }

    /// The review of PR `n` as the pipeline records it: a `review.verdict` event of the repo
    /// (canonical, as `cdamux merge` names it) carrying the sha it judged.
    fn verdict(&self, n: u32, sha: &str, verdict: &str) {
        let data = serde_json::json!({"verdict": verdict, "sha": sha, "base": "develop", "round": 1, "reason": "test", "issue": n, "pr": n});
        let mut ev = cdamux_core::log::NewEvent::new("review.verdict", data).client("test");
        ev.repo = Some(std::fs::canonicalize(self.repo()).unwrap().display().to_string());
        cdamux_core::log::append_at(&self.home().join("cdamux/log"), ev, cdamux_core::log::now_millis(), u64::MAX).unwrap();
    }

    /// `approved` for the current head of the PR branch.
    fn approve(&self, n: u32, branch: &str) {
        self.verdict(n, &self.remote_head(branch), "approved");
    }

    fn events(&self, kind: &str) -> Vec<Value> {
        std::fs::read_to_string(self.home().join("cdamux/log/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == kind)
            .collect()
    }

    /// A perl process holding `<repo>/.orch/merge.lock` (flock(2), as the kernel lock of both
    /// lock paths); stock macOS has no flock(1).
    fn hold_lock(&self) -> Child {
        let lock = self.repo().join(".orch/merge.lock");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        let mut holder = Command::new("perl")
            .args(["-MFcntl=:flock", "-e", "$|=1; open(F,'>>',$ARGV[0]) or die; flock(F,LOCK_EX) or die; print qq(ok\\n); sleep 30;"])
            .arg(&lock)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(holder.stdout.take().unwrap()), &mut line).unwrap();
        holder
    }
}

/// I1 (#960): a behind meta PR is re-verified at `gate` after the rebase, not skipped as
/// docs-only; a red gate merges nothing.
#[test]
fn a_behind_meta_pr_is_reverified_at_the_gate_level() {
    if !have("bash") {
        return;
    }
    for (agents, merges) in [
        ("verify-slice: true\nverify-gate: false", false),
        ("verify-slice: true\nverify-gate: true", true),
        // No gate line: the gate falls back to `verify:`, which still runs.
        ("verify: false", false),
    ] {
        let lab = Lab::new();
        lab.sibling_push("AGENTS.md", agents);
        lab.pr_branch(7, "feat/meta", &[("foam/plans/PLAN-7-x.md", "plan")]);
        lab.approve(7, "feat/meta");
        lab.sibling_push("other.txt", "moved");
        let repo = lab.repo();
        let out = lab.command(&[repo.to_str().unwrap(), "7"]).env("ORCH_MERGE_REBASE_VERIFY", "").output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!((out.status.success(), lab.merged_by_gh()), (merges, merges), "{agents}: {err}");
    }
}

// --- secrets (slice 1.3) --------------------------------------------------------------------

/// A key that reached the PR by another route than the broker does not land, also when a later
/// commit removes it; a waiver in the repo is ignored, one in the host config merges.
#[test]
fn a_secret_in_any_commit_of_the_pr_is_not_merged() {
    if !have("bash") {
        return;
    }
    let lab = Lab::new();
    // Built at run time: written out, it would refuse this repository.
    let dashes = "-".repeat(5);
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCfake";
    let key = format!("{dashes}BEGIN PRIVATE KEY{dashes}\n{body}\n{dashes}END PRIVATE KEY{dashes}\n");
    lab.pr_branch(1, "feat/key", &[("id.pem", &key)]);
    let sib = lab.sib();
    git(&sib, &["checkout", "-q", "feat/key"]);
    git(&sib, &["rm", "-q", "id.pem"]);
    write(&sib, "src.txt", "code");
    git(&sib, &["add", "src.txt"]);
    git(&sib, &["commit", "-qm", "remove the key"]);
    git(&sib, &["push", "-q", "origin", "feat/key"]);

    let r = lab.merge(1);
    assert_eq!((r.rc, lab.merged_by_gh()), (1, false), "{}", r.out);
    assert!(r.out.contains("id.pem:1: private-key") && !r.out.contains(body), "{}", r.out);
    let events = lab.events("pr");
    let denied = events.iter().find(|e| e["data"]["action"] == "secrets").unwrap();
    assert_eq!((&denied["data"]["findings"][0]["path"], &denied["data"]["findings"][0]["line"]), (&Value::from("id.pem"), &Value::from(1)));
    assert!(!std::fs::read_to_string(lab.home().join("cdamux/log/events.jsonl")).unwrap().contains(body));
    // `--no-verdict` lifts the review only.
    let r = lab.merge_raw(1, &["--allow-paths", "any", "--no-verdict", "urgent"], &[]);
    assert_eq!((r.rc, lab.merged_by_gh()), (1, false), "{}", r.out);

    let fingerprint = denied["data"]["findings"][0]["fingerprint"].as_str().unwrap();
    let waiver = format!("schema_version = 1\n[secrets]\nwaive = [\"{fingerprint}\"]\n");
    write(&lab.repo(), ".config/cdamux/config.toml", &waiver);
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("XDG_CONFIG_HOME", "")]);
    assert_eq!((r.rc, lab.merged_by_gh()), (1, false), "{}", r.out);
    write(&lab.home(), "host.toml", &waiver);
    let host = lab.home().join("host.toml");
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("CDAMUX_CONFIG", host.to_str().unwrap())]);
    assert_eq!((r.rc, lab.merged_by_gh()), (0, true), "{}", r.out);
}

// --- verify after a rebase: true cause, command of the base (slice 1.1) --------------------

/// PR 1 one commit behind, with `base` files on the default branch and `pr` files in the PR,
/// merged with no `ORCH_MERGE_REBASE_VERIFY` override.
fn verify_behind(base: &[(&str, &str)], pr: &[(&str, &str)], env: &[(&str, &str)]) -> (Lab, Ran) {
    let lab = Lab::new();
    for (file, content) in base {
        lab.sibling_push(file, content);
    }
    let files: Vec<_> = pr.iter().copied().chain([("src.txt", "code")]).collect();
    lab.pr_branch(1, "feat/v", &files);
    lab.sibling_push("moved.txt", "moved");
    let mut all = vec![("ORCH_MERGE_REBASE_VERIFY", "")];
    all.extend_from_slice(env);
    let r = lab.merge_with(1, &["--allow-paths", "any"], &all);
    (lab, r)
}

/// The log a refusal names exists and is the one of PR 1.
fn assert_names_its_log(r: &Ran) -> String {
    let log = r.out.split("log: ").nth(1).and_then(|l| l.split(')').next()).unwrap_or_else(|| panic!("no log named: {}", r.out));
    assert!(log.ends_with("/.orch/merge-verify-pr1.log"), "{log}");
    read(Path::new(log))
}

#[test]
fn outcome_verify_failed_names_the_command_and_its_log() {
    let (lab, r) = verify_behind(&[("AGENTS.md", "verify: echo boom; exit 3")], &[], &[]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("verify failed after rebase on origin/develop (exit 3, command `echo boom; exit 3`"), "{}", r.out);
    assert!(!r.out.contains("time limit") && !r.out.contains("no verify command"), "{}", r.out);
    assert!(assert_names_its_log(&r).contains("boom"));
    let printed = r.out.find("merge-lock: verify (AGENTS.md:verify, base origin/develop): echo boom; exit 3");
    assert!(printed.is_some_and(|p| p < r.out.find("\nboom").unwrap()), "printed before it runs: {}", r.out);
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("failed");
}

#[test]
fn outcome_time_limit_reached_kills_the_whole_command() {
    let t = Instant::now();
    // The background child holds the output pipes: only killing the group ends the run.
    let (lab, r) = verify_behind(&[("AGENTS.md", "verify: sleep 60 & sleep 60")], &[], &[("ORCH_MERGE_VERIFY_TIMEOUT", "1")]);
    assert!(t.elapsed() < Duration::from_secs(45), "not waited for: {:?}", t.elapsed());
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("verify time limit reached after rebase on origin/develop (1s, ORCH_MERGE_VERIFY_TIMEOUT"), "{}", r.out);
    assert!(!r.out.contains("verify failed"), "{}", r.out);
    assert_names_its_log(&r);
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("time limit");
}

#[test]
fn outcome_no_command_declared_gives_the_line_to_add_and_no_log() {
    // Prose is not a declaration, and a declaration added by the PR does not count.
    let (lab, r) = verify_behind(&[("AGENTS.md", "Run `npm test` before a PR.")], &[(".cda/verify.toml", "slice = \"true\"")], &[]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("no verify command declared on origin/develop: add the line `verify: <your test command>` to AGENTS.md on develop"), "{}", r.out);
    assert!(!r.out.contains("verify failed") && !r.out.contains("log: "), "{}", r.out);
    assert!(!lab.merged_by_gh());
}

#[test]
fn a_pr_that_changes_the_command_is_verified_with_the_old_one() {
    for (base, pr, merges) in [("verify: false", "verify: true", false), ("verify: true", "verify: false", true)] {
        let (lab, r) = verify_behind(&[("AGENTS.md", base)], &[("AGENTS.md", pr)], &[]);
        assert_eq!((r.rc == 0, lab.merged_by_gh()), (merges, merges), "base {base}, pr {pr}: {}", r.out);
    }
}

#[test]
fn a_leftover_background_process_does_not_stall_a_green_verify() {
    let t = Instant::now();
    let (lab, r) = verify_behind(&[("AGENTS.md", "verify: sleep 60 & true")], &[], &[]);
    assert!(t.elapsed() < Duration::from_secs(45), "waited for the leftover: {:?}", t.elapsed());
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(lab.merged_by_gh());
}

#[test]
fn sigterm_while_waiting_for_a_heavy_slot_ends_the_merge() {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/v", &[("src.txt", "code")]);
    lab.approve(1, "feat/v");
    lab.sibling_push("moved.txt", "moved");
    let mut holder = Command::new("sleep").arg("60").spawn().unwrap();
    let slot = lab.home().join(format!("cdamux/heavy/slot-1.{}", holder.id()));
    std::fs::create_dir_all(&slot).unwrap();
    let repo = lab.repo();
    let mut child = lab
        .command(&[repo.to_str().unwrap(), "1", "--allow-paths", "any"])
        .env("ORCH_MERGE_REBASE_VERIFY", "heavy true")
        .env("ORCH_HEAVY_SLOTS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let t = Instant::now();
    while !lab.events("lock").iter().any(|e| e["data"]["name"] == "heavy" && e["data"]["action"] == "wait") {
        assert!(t.elapsed() < Duration::from_secs(20), "never queued");
        std::thread::sleep(Duration::from_millis(50));
    }
    Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    while child.try_wait().unwrap().is_none() {
        assert!(t.elapsed() < Duration::from_secs(40), "SIGTERM ignored in the queue");
        std::thread::sleep(Duration::from_millis(50));
    }
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(143));
    lab.assert_no_temp_worktree("SIGTERM in the queue");
}

/// A cancel while queued behind another merge must not land the PR once the lock is free.
#[test]
fn a_signal_while_waiting_for_the_merge_lock_merges_nothing() {
    use std::os::unix::process::CommandExt;
    for (name, sig) in [("HUP", 1), ("QUIT", 3), ("TERM", 15)] {
        let lab = Lab::new();
        lab.pr_branch(1, "feat/v", &[("src.txt", "code")]);
        lab.approve(1, "feat/v");
        let mut holder = lab.hold_lock();
        let repo = lab.repo();
        let mut command = lab.command(&[repo.to_str().unwrap(), "1", "--allow-paths", "any"]);
        // A test run started in the background may ignore the signal: the merge would too.
        // SAFETY: `signal` is async-signal-safe.
        unsafe {
            command.pre_exec(move || {
                extern "C" {
                    fn signal(sig: i32, handler: usize) -> usize;
                }
                signal(sig, 0); // SIG_DFL
                Ok(())
            })
        };
        let mut child = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let t = Instant::now();
        while !lab.events("lock").iter().any(|e| e["data"]["name"] == "merge" && e["data"]["action"] == "wait") {
            assert!(t.elapsed() < Duration::from_secs(20), "{name}: never queued");
            std::thread::sleep(Duration::from_millis(50));
        }
        Command::new("kill").args([format!("-{name}"), child.id().to_string()]).status().unwrap();
        while child.try_wait().unwrap().is_none() {
            assert!(t.elapsed() < Duration::from_secs(25), "{name}: still queued");
            std::thread::sleep(Duration::from_millis(50));
        }
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(128 + sig), "{name}");
        assert!(!lab.merged_by_gh(), "{name}");
    }
}

/// The verify has its own process group: a SIGKILL of the merge must not orphan it.
#[test]
fn a_killed_merge_leaves_no_verify_running() {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/v", &[("src.txt", "code")]);
    lab.approve(1, "feat/v");
    lab.sibling_push("moved.txt", "moved");
    let marker = lab.home().join("verify.pid");
    let repo = lab.repo();
    let mut child = lab
        .command(&[repo.to_str().unwrap(), "1", "--allow-paths", "any"])
        .env("ORCH_MERGE_REBASE_VERIFY", format!("sleep 60 & echo $! > '{}'; wait", marker.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let t = Instant::now();
    let pid = loop {
        let text = std::fs::read_to_string(&marker).unwrap_or_default();
        if text.ends_with('\n') {
            break text.trim().to_string();
        }
        assert!(t.elapsed() < Duration::from_secs(20), "verify never started");
        std::thread::sleep(Duration::from_millis(50));
    };
    child.kill().unwrap();
    child.wait().unwrap();
    // Gone, or a zombie nobody reaped yet.
    let running = || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "));
    while running() {
        assert!(t.elapsed() < Duration::from_secs(40), "the verify outlived the merge");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One release of grace: a command detected from the base files runs, with the line to add.
#[test]
fn an_undeclared_command_detected_from_files_warns_and_still_runs() {
    if !have("make") {
        return;
    }
    let (_, r) = verify_behind(&[("Makefile", "test:\n\t@false")], &[], &[]);
    assert!(r.out.contains("merge-lock: warning: no verify command declared on origin/develop"), "{}", r.out);
    assert!(r.out.contains("\nverify: make test\n"), "the exact line: {}", r.out);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("verify failed after rebase"), "{}", r.out);
}

#[test]
fn a_declaration_behind_a_symlink_is_read() {
    let lab = Lab::new();
    lab.sibling_push("doc/agents.md", "verify: echo linked; false");
    let sib = lab.sib();
    std::os::unix::fs::symlink("doc/agents.md", sib.join("CLAUDE.md")).unwrap();
    std::os::unix::fs::symlink("CLAUDE.md", sib.join("AGENTS.md")).unwrap();
    git(&sib, &["add", "AGENTS.md", "CLAUDE.md"]);
    git(&sib, &["commit", "-qm", "link"]);
    git(&sib, &["push", "-q", "origin", "develop"]);
    lab.pr_branch(1, "feat/v", &[("src.txt", "code")]);
    lab.sibling_push("moved.txt", "moved");
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_VERIFY", "")]);
    assert!(r.out.contains("command `echo linked; false`"), "{}", r.out);
}

fn write(dir: &Path, file: &str, content: &str) {
    let p = dir.join(file);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, format!("{content}\n")).unwrap();
}

fn kill(mut child: Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

// --- --background (slice 1.2) ----------------------------------------------------------

/// A behind PR 1 whose caller is the orchestrator `a-orch1`, merged with `--background`.
/// `verify` runs after the rebase. The call runs in its own process group, which is then
/// killed, as a client does with the group of a finished command.
fn background(lab: &Lab, verify: &str) -> Ran {
    use std::os::unix::process::CommandExt;
    lab.state_agent("a-orch1", "orchestrator");
    let repo = lab.repo();
    let mut command = lab.command(&[repo.to_str().unwrap(), "1", "--allow-paths", "any", "--background"]);
    command.env("CDAMUX_AGENT_ID", "a-orch1").env("ORCH_MERGE_REBASE_VERIFY", verify);
    command.process_group(0).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = command.spawn().unwrap();
    let group = child.id();
    // Ends only once no process holds the pipes: the detached merge must not keep them.
    let out = child.wait_with_output().unwrap();
    let _ = Command::new("kill").args(["-KILL", "--", &format!("-{group}")]).output();
    Ran {
        rc: out.status.code().unwrap_or(-1),
        out: format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout)),
    }
}

fn behind_pr() -> Lab {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/v", &[("src.txt", "code")]);
    lab.approve(1, "feat/v");
    lab.sibling_push("moved.txt", "moved");
    lab
}

fn wait_for<T>(what: &str, limit: Duration, mut ready: impl FnMut() -> Option<T>) -> T {
    let t = Instant::now();
    loop {
        if let Some(v) = ready() {
            return v;
        }
        assert!(t.elapsed() < limit, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The one result message of `a-orch1`.
fn result_message(lab: &Lab, limit: Duration) -> Value {
    let inbox = lab.home().join("cdamux/inbox/a-orch1.jsonl");
    let read = || std::fs::read_to_string(&inbox).unwrap_or_default();
    wait_for("the result message", limit, || read().ends_with('\n').then_some(()));
    // A second message would follow at once.
    std::thread::sleep(Duration::from_millis(500));
    let text = read();
    assert_eq!(text.lines().count(), 1, "{text}");
    let m: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((m["from"].as_str(), m["to"].as_str()), (Some("merge-pr1"), Some("a-orch1")), "{m}");
    let log = m["ref"].as_str().unwrap();
    assert!(log.contains("/.orch/merge-pr1-") && Path::new(log).is_file(), "{log}");
    m
}

/// Holds the verify until the test writes `go`, and records the pid of the merge that runs it.
fn gated_verify(lab: &Lab) -> String {
    let home = lab.home();
    format!("echo $PPID > '{0}/merge.pid'; while [ ! -e '{0}/go' ]; do sleep 0.05; done", home.display())
}

fn merge_pid(lab: &Lab) -> String {
    let marker = lab.home().join("merge.pid");
    wait_for("the verify", Duration::from_secs(30), || {
        std::fs::read_to_string(&marker).ok().filter(|t| t.ends_with('\n')).map(|t| t.trim().to_string())
    })
}

/// The merge lock is free and nothing is left of the interrupted merge.
fn assert_free_and_intact(lab: &Lab) {
    assert!(!lab.merged_by_gh());
    assert!(!lab.develop_has("src.txt"));
    let repo = lab.repo();
    let free = lab.command(&["--repo", repo.to_str().unwrap(), "--", "true"]).status().unwrap();
    assert!(free.success(), "the merge lock is still held: {free:?}");
}

#[test]
fn background_returns_at_once_and_sends_one_done_message_when_merged() {
    let lab = behind_pr();
    let r = background(&lab, &gated_verify(&lab));
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(r.out.contains("PR #1 merging in the background") && r.out.contains("result message to a-orch1"), "{}", r.out);
    merge_pid(&lab);
    assert!(!lab.merged_by_gh() && !lab.home().join("cdamux/inbox/a-orch1.jsonl").exists(), "returned before the merge ended");
    std::fs::write(lab.home().join("go"), "").unwrap();
    let m = result_message(&lab, Duration::from_secs(30));
    assert_eq!(m["kind"], "done", "{m}");
    assert!(m["text"].as_str().unwrap().starts_with("repo: merged PR #1 (feat/v at "), "{m}");
    assert!(lab.develop_has("src.txt"));
}

#[test]
fn background_sends_an_error_with_the_refusal_when_not_merged() {
    let lab = behind_pr();
    let r = background(&lab, "exit 3");
    assert_eq!(r.rc, 0, "started, not merged: {}", r.out);
    let m = result_message(&lab, Duration::from_secs(30));
    assert_eq!(m["kind"], "error", "{m}");
    assert!(m["text"].as_str().unwrap().contains("PR #1 not merged: verify failed after rebase on origin/develop (exit 3"), "{m}");
    assert_free_and_intact(&lab);
}

/// Stopped (TERM to the merge or to its supervisor) or killed outright: the caller is told.
#[test]
fn an_interrupted_background_merge_frees_the_lock_and_tells_the_caller() {
    for (signal, supervisor, code) in [("TERM", false, 15), ("TERM", true, 15), ("KILL", false, 9)] {
        let lab = behind_pr();
        let r = background(&lab, &gated_verify(&lab));
        assert_eq!(r.rc, 0, "{}", r.out);
        let merge = merge_pid(&lab);
        let pid = if supervisor { r.out.split("(pid ").nth(1).unwrap().split(',').next().unwrap().to_string() } else { merge };
        assert!(Command::new("kill").args([format!("-{signal}"), pid]).status().unwrap().success());
        let m = result_message(&lab, Duration::from_secs(30));
        assert_eq!(m["kind"], "error", "{signal} {supervisor}: {m}");
        let text = m["text"].as_str().unwrap();
        assert!(text.ends_with(&format!("PR #1 merge interrupted by signal {code}; PR state: OPEN")), "{text}");
        assert_free_and_intact(&lab);
    }
}

#[test]
fn background_without_a_calling_agent_leaves_the_result_in_the_log() {
    let lab = behind_pr();
    let repo = lab.repo();
    let out = lab.command(&[repo.to_str().unwrap(), "1", "--allow-paths", "any", "--background"]).output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.contains("no CDAMUX_AGENT_ID, so no message"), "{out}");
    let log = out.split("log ").nth(1).unwrap().split(')').next().unwrap().to_string();
    wait_for("the result line", Duration::from_secs(30), || {
        std::fs::read_to_string(&log).ok().filter(|t| t.contains("merge-lock: result (done): repo: merged PR #1"))
    });
}

/// The acceptance of slice 1.2 in real time: `cargo test --test merge_cli -- --ignored`.
#[test]
#[ignore = "takes 20 minutes"]
fn a_twenty_minute_verify_ends_with_the_right_result() {
    let lab = behind_pr();
    let t = Instant::now();
    let r = background(&lab, "sleep 1200");
    assert!(r.rc == 0 && t.elapsed() < Duration::from_secs(30), "{}", r.out);
    let m = result_message(&lab, Duration::from_secs(1500));
    assert!(t.elapsed() >= Duration::from_secs(1200));
    assert_eq!(m["kind"], "done", "{m}");
    assert!(lab.develop_has("src.txt"));
}

// --- test_merge_lock_rebase.sh ---------------------------------------------------------

#[test]
fn behind_and_clean_is_rebased_verified_pushed_with_a_lease_and_merged_on_the_new_head() {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/a", &[("a.txt", "a")]);
    lab.sibling_push("b.txt", "b");
    let old = lab.remote_head("feat/a");
    let verify_log = lab.tmp.path().join("verify.log");
    let verify = format!("echo ran >>'{}'; test -f b.txt", verify_log.display());
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_VERIFY", &verify)]);
    assert_eq!(r.rc, 0, "{}", r.out);
    let new = lab.remote_head("feat/a");
    assert_ne!(new, old, "head rewritten");
    git(&lab.repo(), &["fetch", "-q", "origin", "develop", "feat/a"]);
    git(&lab.repo(), &["merge-base", "--is-ancestor", "origin/develop", &new]);
    assert_eq!(std::fs::read_to_string(&verify_log).unwrap().lines().count(), 1, "verify ran once on the rebased tree");
    assert!(lab.gh_log().contains(&format!("pr merge 1 --rebase --match-head-commit {new}")), "merge pinned to the new head");
    assert!(lab.develop_has("a.txt") && lab.develop_has("b.txt"));
    assert!(r.out.contains("is behind origin/develop; rebasing"), "{}", r.out);
    lab.assert_no_temp_worktree("behind-clean");
}

#[test]
fn behind_and_conflicting_is_refused_nothing_rewritten_worktree_removed() {
    let lab = Lab::new();
    lab.pr_branch(2, "feat/c", &[("c.txt", "mine")]);
    lab.sibling_push("c.txt", "theirs");
    let old = lab.remote_head("feat/c");
    let r = lab.merge(2);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("merge-lock: PR #2 not merged: behind origin/develop and the rebase conflicts"), "{}", r.out);
    assert_eq!(lab.remote_head("feat/c"), old);
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("behind-conflict");
}

#[test]
fn behind_and_docs_only_skips_the_verify() {
    let lab = Lab::new();
    lab.pr_branch(3, "feat/d", &[("doc/d.md", "d")]);
    lab.sibling_push("e.txt", "e");
    let verify_log = lab.tmp.path().join("verify.log");
    let verify = format!("echo ran >>'{}'", verify_log.display());
    let r = lab.merge_with(3, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_VERIFY", &verify)]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(!verify_log.exists(), "docs-only diff skipped verify");
    assert!(r.out.contains("docs-only diff, verify skipped"), "{}", r.out);
    lab.assert_no_temp_worktree("docs-only");
}

#[test]
fn behind_with_a_red_verify_is_refused_and_not_published() {
    let lab = Lab::new();
    lab.pr_branch(4, "feat/f", &[("f.txt", "f")]);
    lab.sibling_push("g.txt", "g");
    let old = lab.remote_head("feat/f");
    let r = lab.merge_with(4, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_VERIFY", "echo boom; false")]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("verify failed after rebase on origin/develop"), "{}", r.out);
    assert!(r.out.contains("boom"), "the log tail is shown: {}", r.out);
    assert_eq!(lab.remote_head("feat/f"), old, "red rebase not published");
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("red verify");
}

#[test]
fn behind_fork_pr_is_refused_with_a_clear_message() {
    let lab = Lab::new();
    lab.pr_branch(4, "feat/f", &[("f.txt", "f")]);
    lab.sibling_push("g.txt", "g");
    lab.flag("fork");
    let r = lab.merge(4);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("comes from a fork"), "{}", r.out);
}

#[test]
fn behind_with_red_ci_on_the_new_head_is_refused() {
    let lab = Lab::new();
    lab.pr_branch(6, "feat/i", &[("i.txt", "i")]);
    lab.sibling_push("j.txt", "j");
    lab.flag("ci-red");
    let r = lab.merge(6);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("checks red on the rebased head"), "{}", r.out);
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("red CI");
}

#[test]
fn behind_with_no_checks_needs_the_env_or_the_agents_marker() {
    let lab = Lab::new();
    lab.pr_branch(6, "feat/i", &[("i.txt", "i")]);
    lab.flag("ci-none");
    lab.sibling_push("j2.txt", "j2");
    let r = lab.merge(6);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("checks none on the rebased head"), "{}", r.out);
    lab.sibling_push("j3.txt", "j3");
    let r = lab.merge_with(6, &["--allow-paths", "any"], &[("ORCH_ALLOW_NO_CHECKS", "1")]);
    assert_eq!(r.rc, 0, "allow-no-checks merges: {}", r.out);

    lab.pr_branch(7, "feat/k", &[("k.txt", "k")]);
    lab.sibling_push("j4.txt", "j4");
    std::fs::write(lab.repo().join("AGENTS.md"), "orch: allow-no-checks\n").unwrap();
    let r = lab.merge(7);
    assert_eq!(r.rc, 0, "AGENTS.md allow-no-checks merges: {}", r.out);
}

// --- CI on a PR that is already up to date with its base (ADR-032 decision 4) ----------

/// An up-to-date code PR under the CI answer `flag`, merged once.
fn merge_up_to_date(flag: &str, marker: bool) -> (Lab, Ran) {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/a", &[("a.txt", "a")]);
    if marker {
        std::fs::write(lab.repo().join("AGENTS.md"), "orch: allow-no-checks\n").unwrap();
    }
    lab.flag(flag);
    let r = lab.merge(1);
    (lab, r)
}

fn assert_ci_refused(flag: &str, marker: bool, state: &str) {
    let (lab, r) = merge_up_to_date(flag, marker);
    assert_eq!(r.rc, 1, "{flag}: {}", r.out);
    assert!(r.out.contains(&format!("not merged: checks {state} on the head ")), "{flag}: {}", r.out);
    assert!(!lab.merged_by_gh(), "{flag}");
}

#[test]
fn up_to_date_with_red_checks_is_refused() {
    assert_ci_refused("ci-red", false, "red");
    assert_ci_refused("ci-red", true, "red");
}

#[test]
fn up_to_date_with_pending_checks_is_refused() {
    assert_ci_refused("ci-pending", false, "pending");
    assert_ci_refused("ci-pending", true, "pending");
}

#[test]
fn up_to_date_with_no_checks_is_refused_without_the_agents_marker() {
    assert_ci_refused("ci-none", false, "none");
    assert_ci_refused("ci-unreported", false, "none");
}

#[test]
fn up_to_date_with_skipped_and_neutral_checks_merges() {
    let (lab, r) = merge_up_to_date("ci-skipped", false);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(lab.merged_by_gh());
}

#[test]
fn up_to_date_with_no_checks_merges_with_the_agents_marker() {
    for flag in ["ci-none", "ci-unreported"] {
        let (lab, r) = merge_up_to_date(flag, true);
        assert_eq!(r.rc, 0, "{flag}: {}", r.out);
        assert!(lab.gh_log().contains("pr checks 1"), "{flag}: CI was read: {}", lab.gh_log());
        let checks: Vec<_> = lab.events("pr").into_iter().filter(|e| e["data"]["action"] == "checks").collect();
        assert_eq!(checks.len(), 1, "{flag}");
        assert_eq!(checks[0]["data"]["state"], "green", "{flag}");
    }
}

#[test]
fn mergeable_unknown_is_asked_again_then_merges() {
    let lab = Lab::new();
    lab.pr_branch(7, "feat/k", &[("k.txt", "k")]);
    lab.sibling_push("l.txt", "l");
    lab.set("unknown", "1");
    let r = lab.merge_with(7, &["--allow-paths", "any"], &[("ORCH_MERGEABLE_WAIT", "20"), ("ORCH_MERGEABLE_POLL", "0.1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(std::fs::read_to_string(lab.stub().join("unknown")).unwrap().trim(), "0", "mergeable was polled again");
}

#[test]
fn a_github_head_that_lags_after_the_push_is_polled_until_the_new_sha() {
    let lab = Lab::new();
    lab.pr_branch(10, "feat/r", &[("r.txt", "r")]);
    lab.sibling_push("s.txt", "s");
    std::fs::write(lab.stub().join("stale"), format!("{}\n", lab.remote_head("feat/r"))).unwrap();
    lab.set("lag", "2");
    let r = lab.merge_with(10, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_POLL", "0.1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(std::fs::read_to_string(lab.stub().join("lag")).unwrap().trim(), "0", "polled past the stale answers");
}

#[test]
fn a_head_that_never_shows_the_rebased_sha_is_refused_after_the_bound() {
    let lab = Lab::new();
    lab.pr_branch(11, "feat/t", &[("t.txt", "t")]);
    lab.sibling_push("u.txt", "u");
    std::fs::write(lab.stub().join("stale"), format!("{}\n", lab.remote_head("feat/t"))).unwrap();
    lab.set("lag", "1000");
    let t = Instant::now();
    let r = lab.merge_with(11, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_WAIT", "1"), ("ORCH_MERGE_REBASE_POLL", "0.1")]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("GitHub still shows head"), "{}", r.out);
    assert!(t.elapsed() >= Duration::from_secs(1), "waited for the bound");
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("stale head");
}

#[test]
fn a_third_sha_on_the_head_is_refused_without_waiting_for_the_bound() {
    let lab = Lab::new();
    lab.pr_branch(12, "feat/v", &[("v.txt", "v")]);
    lab.sibling_push("w.txt", "w");
    std::fs::write(lab.stub().join("stale"), format!("{}\n", "a".repeat(40))).unwrap();
    lab.set("lag", "1000");
    let t = Instant::now();
    let r = lab.merge_with(12, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_WAIT", "30"), ("ORCH_MERGE_REBASE_POLL", "0.1")]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains(&format!("GitHub still shows head {}", "a".repeat(40))), "{}", r.out);
    assert!(t.elapsed() < Duration::from_secs(20), "refused at once, not after the bound");
    assert!(!lab.merged_by_gh());
}

#[test]
fn a_head_moved_during_the_verify_loses_the_lease_and_is_not_merged() {
    let lab = Lab::new();
    lab.pr_branch(8, "feat/m", &[("m.txt", "m")]);
    lab.sibling_push("n.txt", "n");
    let old = lab.remote_head("feat/m");
    let sib = lab.sib();
    git(&sib, &["checkout", "-q", "feat/m"]);
    write(&sib, "extra.txt", "extra");
    git(&sib, &["add", "extra.txt"]);
    git(&sib, &["commit", "-qm", "author pushes meanwhile"]);
    git(&sib, &["checkout", "-q", "develop"]);
    let verify = format!("git -C '{}' push -q origin feat/m", sib.display());
    let r = lab.merge_with(8, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_VERIFY", &verify)]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("leased update of feat/m failed"), "{}", r.out);
    assert_ne!(lab.remote_head("feat/m"), old, "the author's push is kept");
    assert!(!lab.merged_by_gh());
    lab.assert_no_temp_worktree("lost lease");
}

#[test]
fn sigterm_during_the_verify_removes_the_temp_worktree_and_exits_143() {
    let lab = Lab::new();
    lab.pr_branch(9, "feat/p", &[("p.txt", "p")]);
    lab.approve(9, "feat/p");
    lab.sibling_push("q.txt", "q");
    let marker = lab.tmp.path().join("in-verify");
    let verify = format!("touch '{}'; sleep 5", marker.display());
    let repo = lab.repo();
    let mut child = lab
        .command(&[repo.to_str().unwrap(), "9", "--allow-paths", "any"])
        .env("ORCH_MERGE_REBASE_VERIFY", verify)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let t = Instant::now();
    while !marker.exists() {
        assert!(t.elapsed() < Duration::from_secs(20), "verify never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    let rc = child.wait().unwrap().code();
    assert_eq!(rc, Some(143));
    lab.assert_no_temp_worktree("SIGTERM");
    assert!(!lab.merged_by_gh());
    // A cancel is not a red verify in the log.
    let ends = lab.events("verify.end");
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!((&ends[0]["data"]["class"], &ends[0]["data"]["detail"]), (&Value::from("infra"), &Value::from("stopped by a signal")));
}

#[test]
fn not_behind_merges_with_no_rebase_and_no_verify() {
    let lab = Lab::new();
    lab.pr_branch(5, "feat/h", &[("h.txt", "h")]);
    let verify_log = lab.tmp.path().join("verify.log");
    let verify = format!("echo ran >>'{}'", verify_log.display());
    let r = lab.merge_with(5, &["--allow-paths", "any"], &[("ORCH_MERGE_REBASE_VERIFY", &verify)]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(!verify_log.exists(), "a fresh PR runs no verify");
    let head = lab.remote_head("feat/h");
    assert!(lab.gh_log().contains(&format!("pr merge 5 --rebase --match-head-commit {head}")));
    assert!(r.out.contains("merge-lock: merged PR #5 (feat/h at "), "{}", r.out);
}

#[test]
fn no_rebase_refuses_a_behind_pr_and_leaves_its_head() {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/a", &[("a.txt", "a")]);
    lab.sibling_push("b.txt", "b");
    let old = lab.remote_head("feat/a");
    let r = lab.merge_with(1, &["--allow-paths", "any", "--no-rebase"], &[]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("not merged: behind origin/develop and --no-rebase is set"), "{}", r.out);
    assert_eq!(lab.remote_head("feat/a"), old);
    assert!(!lab.merged_by_gh());
}

// --- test_meta_merge.sh (ADR-016 allowlist + gate) -------------------------------------

#[test]
fn an_allowlisted_pr_merges_with_rebase_pinned_to_its_head() {
    let lab = Lab::new();
    lab.pr_branch(42, "feat/allow", &[("prd/x.md", "meta"), ("plans/y.md", "plan"), ("foam/decisions/z.md", "adr"), ("foam/board/c.md", "card")]);
    lab.approve(42, "feat/allow");
    let r = lab.merge_with(42, &[], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
    let head = lab.remote_head("feat/allow");
    assert!(lab.gh_log().contains(&format!("pr merge 42 --rebase --match-head-commit {head}")), "{}", lab.gh_log());
    assert!(lab.develop_has("foam/board/c.md"));
}

#[test]
fn a_pr_with_a_file_outside_the_allowlist_is_refused_before_anything_is_rewritten() {
    let lab = Lab::new();
    lab.pr_branch(44, "feat/mixed", &[("prd/x.md", "meta"), ("skills/from-worker.sh", "x")]);
    lab.sibling_push("b.txt", "b"); // behind too: the gate comes before the rebase
    let old = lab.remote_head("feat/mixed");
    let r = lab.merge_with(44, &[], &[]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("merge-lock: PR #44 not merged: PR diff outside ADR-016 allowlist"), "{}", r.out);
    assert_eq!(lab.remote_head("feat/mixed"), old);
    assert!(!lab.merged_by_gh());
}

#[test]
fn the_head_diff_is_checked_too_not_only_the_files_github_reports() {
    let lab = Lab::new();
    lab.pr_branch(43, "feat/doc", &[("prd/x.md", "meta"), ("doc/x.md", "docs")]);
    let r = lab.merge_with(43, &[], &[("GH_STUB_PR_FILES", "prd/x.md\nfoam/board/c.md")]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("worktree diff outside ADR-016 allowlist"), "{}", r.out);
    assert!(!lab.merged_by_gh());
}

#[test]
fn a_rename_out_of_a_code_path_cannot_hide_its_old_path() {
    let lab = Lab::new();
    lab.sibling_push("skills/old.sh", "old");
    let sib = lab.sib();
    git(&sib, &["fetch", "-q", "origin", "develop"]);
    git(&sib, &["checkout", "-q", "-B", "feat/rename", "origin/develop"]);
    std::fs::create_dir_all(sib.join("prd")).unwrap();
    git(&sib, &["mv", "skills/old.sh", "prd/new.md"]);
    git(&sib, &["commit", "-qm", "rename into prd"]);
    git(&sib, &["push", "-q", "origin", "feat/rename"]);
    git(&sib, &["checkout", "-q", "develop"]);
    lab.set("pr-3", "feat/rename");
    // GitHub lists only the new path; the head diff (--no-renames) still names the old one.
    let r = lab.merge_with(3, &[], &[("GH_STUB_PR_FILES", "prd/new.md")]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("worktree diff outside ADR-016 allowlist"), "{}", r.out);
    assert!(!lab.merged_by_gh());
}

#[test]
fn a_pr_touching_foam_features_is_never_auto_merged() {
    let lab = Lab::new();
    for (n, file) in [(1, "foam/features/shipped.md"), (2, "foam/features/backlog.md"), (3, "foam/features/index.md")] {
        lab.pr_branch(n, &format!("feat/f{n}"), &[("foam/board/c.md", "card"), (file, "x")]);
        let r = lab.merge_with(n, &[], &[]);
        assert_eq!(r.rc, 1, "{file}: {}", r.out);
        assert!(r.out.contains("outside ADR-016 allowlist"), "{file}: {}", r.out);
    }
    assert!(!lab.merged_by_gh());
}

#[test]
fn allow_paths_any_merges_a_code_pr_the_default_refuses() {
    let lab = Lab::new();
    lab.pr_branch(5, "feat/code", &[("src/main.rs", "fn main() {}")]);
    let r = lab.merge_with(5, &[], &[]);
    assert_eq!(r.rc, 1, "{}", r.out);
    let r = lab.merge_with(5, &["--allow-paths", "any"], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
}

#[test]
fn a_repo_without_rebase_merges_is_refused_with_no_fallback_method() {
    let lab = Lab::new();
    lab.pr_branch(45, "feat/allow", &[("foam/board/c.md", "card")]);
    lab.flag("rebase-off");
    let r = lab.merge_with(45, &[], &[]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("does not allow rebase merges"), "{}", r.out);
    assert!(!lab.merged_by_gh());
}

#[test]
fn mergeable_unknown_is_refused_when_it_stays_unknown() {
    let lab = Lab::new();
    lab.pr_branch(46, "feat/allow", &[("foam/board/c.md", "card")]);
    lab.approve(46, "feat/allow");
    lab.set("unknown", "100");
    let r = lab.merge_with(46, &[], &[]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("mergeable=UNKNOWN"), "{}", r.out);
    assert!(!lab.merged_by_gh());
}

#[test]
fn a_gh_merge_failure_is_a_refusal_with_the_gh_error() {
    let lab = Lab::new();
    lab.pr_branch(47, "feat/allow", &[("foam/board/c.md", "card")]);
    lab.approve(47, "feat/allow");
    std::fs::write(lab.stub().join("merge-fail"), "X required\n").unwrap();
    let r = lab.merge_with(47, &[], &[]);
    assert_eq!(r.rc, 1);
    assert!(r.out.contains("not merged: gh pr merge --rebase failed: X required"), "{}", r.out);
    let merges: Vec<_> = lab.events("pr").into_iter().filter(|e| e["data"]["action"] == "merge").collect();
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0]["data"]["ok"], false);
}

// --- the review verdict (ADR-033 decision 6, #757) ----------------------------------------

/// The verdict table: `approved` and `skipped` for the head merge; `changes_requested`,
/// `simplify`, `error`, a missing verdict and a verdict of another sha refuse with exit 1,
/// before the rebase and before `gh pr merge`. `simplify` never proposes another review.
#[test]
fn the_verdict_table_decides_a_meta_merge() {
    let stale = "0000000000000000000000000000000000000000";
    for (verdict, sha, want) in [
        (Some("approved"), None, None),
        (Some("skipped"), None, None),
        (Some("changes_requested"), None, Some("review verdict of PR #50 is changes_requested")),
        (Some("error"), None, Some("review verdict of PR #50 is error")),
        (Some("simplify"), None, Some("review verdict of PR #50 is simplify")),
        (None, None, Some("no review verdict for PR #50")),
        (Some("approved"), Some(stale), Some("review verdict of PR #50 is stale (judged 0000000")),
    ] {
        // `--allow-paths any` lifts the path limit only (#1038).
        for mode in [&[][..], &["--allow-paths", "any"]] {
            let lab = Lab::new();
            lab.pr_branch(50, "feat/v", &[("foam/board/c.md", "card")]);
            if let Some(v) = verdict {
                lab.verdict(50, sha.unwrap_or(&lab.remote_head("feat/v")), v);
            }
            let r = lab.merge_raw(50, mode, &[]);
            match want {
                None => assert_eq!(r.rc, 0, "{verdict:?} {mode:?}: {}", r.out),
                Some(text) => {
                    assert_eq!(r.rc, 1, "{verdict:?} {mode:?}: {}", r.out);
                    assert!(r.out.contains(text), "{verdict:?}: {}", r.out);
                    let simplify = verdict == Some("simplify");
                    assert_eq!(r.out.contains("cdamux run --mode review"), !simplify, "{verdict:?}: {}", r.out);
                    assert_eq!(r.out.contains("the maintainer's decision"), simplify, "{verdict:?}: {}", r.out);
                    assert!(r.out.contains("--no-verdict"), "says how: {}", r.out);
                    assert!(!lab.merged_by_gh(), "{verdict:?}: a refused PR is never merged");
                }
            }
        }
    }
}

#[test]
fn a_verdict_of_another_pr_does_not_count_and_the_latest_wins() {
    let lab = Lab::new();
    lab.pr_branch(51, "feat/v", &[("foam/board/c.md", "card")]);
    let head = lab.remote_head("feat/v");
    lab.verdict(52, &head, "approved");
    assert_eq!(lab.merge_with(51, &[], &[]).rc, 1, "PR 52's approval is not PR 51's");
    lab.verdict(51, &head, "approved");
    lab.verdict(51, &head, "changes_requested");
    assert_eq!(lab.merge_with(51, &[], &[]).rc, 1, "the latest verdict of the PR wins");
    lab.verdict(51, &head, "approved");
    assert_eq!(lab.merge_with(51, &[], &[]).rc, 0);
}

/// The verdict judges the head as fetched; the rebase of this command is mechanical, verified
/// and CI-watched under the lock, so a behind PR still merges.
#[test]
fn a_behind_pr_is_rebased_and_merged_on_the_verdict_of_its_old_head() {
    let lab = Lab::new();
    lab.pr_branch(53, "feat/v", &[("foam/board/c.md", "card")]);
    lab.approve(53, "feat/v");
    lab.sibling_push("b.txt", "b");
    let r = lab.merge_with(53, &[], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(lab.develop_has("foam/board/c.md"));
}

/// A rebase that CI then stops keeps the review: the new head already carries it.
#[test]
fn the_rebase_carries_the_verdict_over_to_the_new_head() {
    let lab = Lab::new();
    lab.pr_branch(55, "feat/v", &[("foam/board/c.md", "card")]);
    lab.approve(55, "feat/v");
    let old = lab.remote_head("feat/v");
    lab.sibling_push("b.txt", "b");
    lab.flag("ci-red");
    let r = lab.merge_raw(55, &[], &[]);
    assert_eq!(r.rc, 1, "{}", r.out);
    let new = lab.remote_head("feat/v");
    assert_ne!(new, old);
    let last = lab.events("review.verdict").pop().unwrap();
    assert_eq!((last["data"]["verdict"].as_str(), last["data"]["sha"].as_str()), (Some("approved"), Some(new.as_str())));
    lab.unflag("ci-red");
    let r = lab.merge_raw(55, &[], &[]);
    assert_eq!(r.rc, 0, "not stale: {}", r.out);
}

/// The override merges over anything, is logged as a human decision and, after a rebase,
/// records no verdict it did not have.
#[test]
fn no_verdict_overrides_and_is_logged_but_never_becomes_a_verdict() {
    let lab = Lab::new();
    lab.pr_branch(56, "feat/code", &[("src/main.rs", "fn main() {}")]);
    let head = lab.remote_head("feat/code");
    lab.verdict(56, &head, "changes_requested");
    lab.sibling_push("b.txt", "b");
    let r = lab.merge_raw(56, &["--allow-paths", "any", "--no-verdict", "  "], &[]);
    assert_eq!(r.rc, 2, "an empty reason is no reason: {}", r.out);
    let r = lab.merge_raw(56, &["--allow-paths", "any", "--no-verdict", "maintainer: hotfix"], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
    let human = lab.events("human");
    assert_eq!(human.len(), 1);
    assert_eq!((human[0]["data"]["decision"].as_str(), human[0]["data"]["reason"].as_str()), (Some("merge.no-verdict"), Some("maintainer: hotfix")));
    assert_eq!((human[0]["data"]["pr"].as_u64(), human[0]["data"]["head"].as_str()), (Some(56), Some(head.as_str())));
    assert_eq!(lab.events("review.verdict").len(), 1, "nothing carried over");
}

#[test]
fn no_verdict_is_refused_to_workers_and_allowed_to_an_orchestrator() {
    let lab = Lab::new();
    lab.pr_branch(57, "feat/code", &[("src/main.rs", "fn main() {}")]);
    lab.state_agent("a-w1", "worker");
    lab.state_agent("a-o1", "orchestrator");
    let args = ["--allow-paths", "any", "--no-verdict", "x"];
    for env in [("CDAMUX_AGENT_ID", "a-w1"), ("CDAMUX_AGENT_ID", "a-unknown"), ("CDAMUX_AGENT_RUN", "1"), ("CDAMUX_BROKER", "/b.sock")] {
        let r = lab.merge_raw(57, &args, &[env]);
        assert_eq!(r.rc, 1, "{env:?}: {}", r.out);
        assert!(r.out.contains("--no-verdict is refused to workers"), "{env:?}: {}", r.out);
        assert!(!lab.merged_by_gh(), "{env:?}");
    }
    assert!(lab.events("human").is_empty());
    let r = lab.merge_raw(57, &args, &[("CDAMUX_AGENT_ID", "a-o1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(lab.events("human")[0]["actor"]["agent"], "a-o1");
}

// --- `cdamux run --mode review` (#1038) ---------------------------------------------------

/// A small foam-only PR opened by hand: `skipped` without an agent, then a default merge.
#[test]
fn a_small_hand_opened_foam_pr_is_skipped_without_a_reviewer_and_merges() {
    let lab = Lab::new();
    lab.pr_branch(70, "feat/card", &[("foam/board/c.md", "card")]);
    let r = lab.review(70, "approved");
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(r.out.contains("review PR #70: skipped"), "{}", r.out);
    assert_eq!(lab.reviewer_runs(), 0);
    let r = lab.merge_raw(70, &[], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
}

#[test]
fn a_review_records_the_verdict_of_the_head_with_no_fix_step() {
    let lab = Lab::new();
    lab.pr_branch(71, "feat/code", &[("scripts/x.sh", "true")]);
    let r = lab.review(71, "changes_requested");
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("changes_requested"), "{}", r.out);
    assert_eq!(lab.reviewer_runs(), 1, "no fix hop, no second round");
    let findings = r.out.split("findings: ").nth(1).unwrap().trim();
    assert!(read(Path::new(findings)).contains("findings of the stub"), "{findings}");
    let r = lab.merge_raw(71, &["--allow-paths", "any"], &[]);
    assert!(r.out.contains("is changes_requested"), "{}", r.out);

    let r = lab.review(71, "approved");
    assert_eq!(r.rc, 0, "{}", r.out);
    let last = lab.events("review.verdict").pop().unwrap();
    assert_eq!(last["data"]["sha"], lab.remote_head("feat/code"));
    assert_no_review_worktree(&lab);
    let r = lab.merge_raw(71, &["--allow-paths", "any"], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
}

/// The reviewer is told its round; an approval that left points to card says where they are.
#[test]
fn a_second_review_after_a_push_is_round_two_and_names_the_cards() {
    let lab = Lab::new();
    lab.pr_branch(75, "feat/code", &[("scripts/x.sh", "true")]);
    let prompt = || read(&lab.stub().join("reviewer-prompt"));
    assert_eq!(lab.review(75, "changes_requested").rc, 1);
    assert!(prompt().contains("Review round: 1"), "{}", prompt());
    // The same head again is not a new round.
    assert_eq!(lab.review(75, "changes_requested").rc, 1);
    assert!(prompt().contains("Review round: 1"), "{}", prompt());

    let sib = lab.sib();
    git(&sib, &["checkout", "-q", "feat/code"]);
    git(&sib, &["commit", "-q", "--allow-empty", "-m", "fix"]);
    git(&sib, &["push", "-q", "origin", "feat/code"]);
    let r = lab.review_with(75, "approved", &[("STUB_CARDS", "1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(prompt().contains("Review round: 2"), "{}", prompt());
    assert!(r.out.contains("make board cards from `#### Cards` in "), "{}", r.out);

    // A reviewer that crashed after writing `approved`: an `error`, with nothing to card.
    let r = lab.review_with(75, "approved", &[("STUB_CARDS", "1"), ("STUB_RC", "1")]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(!r.out.contains("make board cards"), "{}", r.out);
}

#[test]
fn a_fork_pr_is_not_reviewed_and_records_nothing() {
    let lab = Lab::new();
    lab.pr_branch(72, "feat/code", &[("scripts/x.sh", "true")]);
    lab.flag("fork");
    let r = lab.review(72, "approved");
    assert_eq!(r.rc, 2, "{}", r.out);
    assert!(r.out.contains("comes from a fork"), "{}", r.out);
    assert_eq!(lab.reviewer_runs(), 0);
    assert!(lab.events("review.verdict").is_empty());
}

/// The review of a PR must not run a line of it: tool permissions leave the reviewer no
/// command to run, it starts outside the PR tree, and the checkout runs no hook of the PR.
#[test]
fn review_mode_reads_the_pr_and_runs_none_of_it() {
    let lab = Lab::new();
    let marker = lab.tmp.path().join("pr-code-ran");
    let hook = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
    lab.pr_branch(73, "feat/code", &[("scripts/x.sh", "echo from-the-pr"), (".githooks/post-checkout", &hook)]);
    // A hooks dir tracked in the repo (husky style) resolves inside each worktree.
    git(&lab.sib(), &["checkout", "-q", "feat/code"]);
    git(&lab.sib(), &["update-index", "--chmod=+x", ".githooks/post-checkout"]);
    git(&lab.sib(), &["commit", "-qm", "mode"]);
    git(&lab.sib(), &["push", "-q", "origin", "feat/code"]);
    git(&lab.repo(), &["config", "core.hooksPath", ".githooks"]);
    // Neither guard setting of the caller widens the reviewer.
    let r = lab.review_with(73, "approved", &[("ORCH_GUARD", "text")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(!marker.exists(), "a hook of the PR ran at checkout");

    let args = read(&lab.stub().join("reviewer-args"));
    let args: Vec<&str> = args.lines().collect();
    let after = |flag: &str| args.iter().position(|a| *a == flag).and_then(|i| args.get(i + 1)).copied();
    assert!(args.contains(&"--restricted") && args.contains(&"--strict-mcp-config"), "{args:?}");
    assert_eq!(after("--tools"), Some("Read,Grep,Glob,Write"), "no tool runs a command");
    assert_eq!(after("--permission-mode"), Some("dontAsk"), "{args:?}");
    let settings: Value = serde_json::from_str(&read(&lab.stub().join("reviewer-settings"))).unwrap();
    let allow = settings["permissions"]["allow"].as_array().unwrap();
    assert_eq!(allow.len(), 1, "{settings}");
    assert!(allow[0].as_str().unwrap().starts_with("Edit(//") && allow[0].as_str().unwrap().ends_with("/verdict)"), "{settings}");
    assert!(settings["permissions"]["deny"].as_array().unwrap().iter().any(|d| d == "Bash"), "{settings}");
    assert!(settings.get("hooks").is_none(), "{settings}");

    let cwd = read(&lab.stub().join("reviewer-cwd"));
    let repo = std::fs::canonicalize(lab.repo()).unwrap();
    assert!(!Path::new(cwd.trim()).starts_with(&repo), "the reviewer starts outside the PR tree: {cwd}");
    assert!(read(&lab.stub().join("reviewer-diff")).contains("+echo from-the-pr"), "the diff is handed over");
    assert!(read(&lab.stub().join("reviewer-prompt")).contains("Read-only review"));
    assert_no_review_worktree(&lab);
}

#[test]
fn review_mode_covers_claude_only() {
    let lab = Lab::new();
    lab.pr_branch(74, "feat/code", &[("scripts/x.sh", "true")]);
    let repo = lab.repo();
    let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
        .args(["run", "--mode", "review", "--pr", "74", "--agent", "codex", "--repo"])
        .arg(&repo)
        .env("CDAMUX_HOME", lab.home().join("cdamux"))
        .env("HOME", lab.home())
        .env("PATH", format!("{}:{}", lab.stub().display(), std::env::var("PATH").unwrap_or_default()))
        .env("ORCH_UNGUARDED", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Claude only"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(lab.events("review.verdict").is_empty());
}

#[test]
fn review_mode_is_refused_to_workers_and_allowed_to_an_orchestrator() {
    let lab = Lab::new();
    lab.pr_branch(75, "feat/card", &[("foam/board/c.md", "card")]);
    lab.state_agent("a-w1", "worker");
    lab.state_agent("a-o1", "orchestrator");
    for env in [("CDAMUX_AGENT_ID", "a-w1"), ("CDAMUX_AGENT_RUN", "1"), ("CDAMUX_BROKER", "/b.sock")] {
        let r = lab.review_with(75, "approved", &[env]);
        assert_eq!(r.rc, 2, "{env:?}: {}", r.out);
        assert!(r.out.contains("refused to workers"), "{env:?}: {}", r.out);
    }
    assert!(lab.events("review.verdict").is_empty());
    let r = lab.review_with(75, "approved", &[("CDAMUX_AGENT_ID", "a-o1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
}

/// A stacked PR retargeted after its review shows another diff: the verdict does not follow.
#[test]
fn a_retargeted_pr_needs_a_new_review() {
    let lab = Lab::new();
    lab.pr_branch(76, "feat/code", &[("scripts/x.sh", "true")]);
    let r = lab.review(76, "approved");
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(lab.events("review.verdict")[0]["data"]["base"], "develop");
    git(&lab.repo(), &["push", "-q", "origin", "develop:refs/heads/stack"]);
    lab.set("base", "stack");
    let r = lab.merge_raw(76, &["--allow-paths", "any"], &[]);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert!(r.out.contains("judged against develop, the base is now stack"), "{}", r.out);
    assert!(!lab.merged_by_gh());
    lab.set("base", "develop");
    let r = lab.merge_raw(76, &["--allow-paths", "any"], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
}

fn assert_no_review_worktree(lab: &Lab) {
    assert_eq!(git(&lab.repo(), &["worktree", "list"]).lines().count(), 1);
}

// --- test_merge_lock_reconcile.sh ------------------------------------------------------

/// The reconcile is native (`cdamux board reconcile --pr`); its first gh call is
/// `repo view --json nameWithOwner`. A wrapper around the lab `gh` records that call and whether
/// this process can take the merge lock, then answers it (or fails with `STUB_RECONCILE_RC`).
fn reconcile_stub(lab: &Lab, log: &Path) {
    let gh = lab.stub().join("gh");
    std::fs::rename(&gh, lab.stub().join("gh.real")).unwrap();
    let body = format!(
        r#"#!/usr/bin/env bash
case "$*" in
  *nameWithOwner*)
    echo "reconcile --pr" >>"{log}"
    if perl -MFcntl=:flock -e 'open(my $f, ">>", $ARGV[0]) or die; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)' "{lock}"; then
      echo lock-free >>"{log}"
    else
      echo lock-held >>"{log}"
    fi
    [ "${{STUB_RECONCILE_RC:-0}}" = 0 ] || exit "$STUB_RECONCILE_RC"
    echo '{{"nameWithOwner":"o/r","defaultBranchRef":{{"name":"develop"}}}}' ;;
  *) exec "{real}" "$@" ;;
esac
"#,
        log = log.display(),
        lock = lab.repo().join(".orch/merge.lock").display(),
        real = lab.stub().join("gh.real").display()
    );
    std::fs::write(&gh, body).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn reconcile_lab() -> (Lab, PathBuf) {
    let lab = Lab::new();
    std::fs::create_dir_all(lab.repo().join("foam/board")).unwrap();
    let log = lab.tmp.path().join("reconcile.log");
    std::fs::write(&log, "").unwrap();
    reconcile_stub(&lab, &log);
    lab.pr_branch(1, "feat/m", &[("m.txt", "m")]);
    (lab, log)
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn a_successful_merge_reconciles_once_after_the_lock_is_released() {
    if !have("perl") {
        return;
    }
    let (lab, log) = reconcile_lab();
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_BOARD_RECONCILE", "1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(read(&log), "reconcile --pr\nlock-free\n");
}

#[test]
fn a_refused_merge_a_cmd_and_a_held_lock_do_not_reconcile() {
    if !have("perl") {
        return;
    }
    let (lab, log) = reconcile_lab();
    let env = [("ORCH_BOARD_RECONCILE", "1")];
    lab.pr_branch(2, "feat/behind", &[("old.txt", "old")]);
    lab.sibling_push("newer.txt", "newer");
    lab.flag("fork");
    let r = lab.merge_with(2, &["--allow-paths", "any"], &env);
    assert_eq!(r.rc, 1, "{}", r.out);
    assert_eq!(read(&log), "", "refused merge does not reconcile");
    lab.unflag("fork");

    let repo = lab.repo();
    let out = lab.command(&["--repo", repo.to_str().unwrap(), "--", "sh", "-c", "exit 7"]).envs(env).output().unwrap();
    assert_eq!(out.status.code(), Some(7), "command status is kept");
    assert_eq!(read(&log), "", "-- CMD does not reconcile");

    let holder = lab.hold_lock();
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_MERGE_LOCK_WAIT", "1"), env[0]]);
    kill(holder);
    assert_eq!(r.rc, 75, "{}", r.out);
    assert!(r.out.contains("still held"), "{}", r.out);
    assert_eq!(read(&log), "", "held lock does not reconcile");
}

#[test]
fn a_failing_reconcile_is_a_warning_the_merge_stays_exit_0() {
    if !have("perl") {
        return;
    }
    let (lab, log) = reconcile_lab();
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_BOARD_RECONCILE", "1"), ("STUB_RECONCILE_RC", "1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert!(r.out.contains("board reconcile failed"), "{}", r.out);
    assert_eq!(read(&log), "reconcile --pr\nlock-free\n", "ran once after the release");
}

#[test]
fn reconcile_is_off_with_the_env_or_without_a_board() {
    if !have("perl") {
        return;
    }
    let (lab, log) = reconcile_lab();
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_BOARD_RECONCILE", "0")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(read(&log), "", "ORCH_BOARD_RECONCILE=0 skips");
    std::fs::remove_dir_all(lab.repo().join("foam/board")).unwrap();
    lab.pr_branch(3, "feat/n", &[("n.txt", "n")]);
    let r = lab.merge_with(3, &["--allow-paths", "any"], &[("ORCH_BOARD_RECONCILE", "1")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    assert_eq!(read(&log), "", "no foam/board skips");
}

#[test]
fn help_names_the_reconcile_the_allowlist_and_the_exit_codes() {
    let lab = Lab::new();
    let out = lab.command(&["--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&out.stdout).into_owned();
    for want in ["reconcile", "ADR-016", "--allow-paths", "--no-rebase", "75"] {
        assert!(help.contains(want), "help names {want}: {help}");
    }
}

// --- test_merge_freshness.sh (merge side) ----------------------------------------------

#[test]
fn parallel_sibling_merges_are_serialized_by_the_lock() {
    let lab = Lab::new();
    lab.pr_branch(61, "feat/e", &[("e.txt", "e")]);
    lab.pr_branch(62, "feat/f", &[("f.txt", "f")]);
    lab.approve(61, "feat/e");
    lab.approve(62, "feat/f");
    let repo = lab.repo();
    let spawn = |n: &str| {
        lab.command(&[repo.to_str().unwrap(), n, "--allow-paths", "any"])
            .env("ORCH_MERGE_LOCK_WAIT", "60")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let (a, b) = (spawn("61"), spawn("62"));
    let (a, b) = (a.wait_with_output().unwrap(), b.wait_with_output().unwrap());
    let errs = format!("{}{}", String::from_utf8_lossy(&a.stderr), String::from_utf8_lossy(&b.stderr));
    assert_eq!((a.status.code(), b.status.code()), (Some(0), Some(0)), "{errs}");
    assert!(!lab.stub().join("overlap").exists(), "merges overlapped (no merge lock)");
    assert!(lab.develop_has("e.txt") && lab.develop_has("f.txt"), "develop holds both PRs");
}

#[test]
fn a_held_lock_exits_75_after_the_bounded_wait_and_the_command_does_not_run() {
    if !have("perl") {
        return;
    }
    let lab = Lab::new();
    lab.pr_branch(1, "feat/m", &[("m.txt", "m")]);
    let holder = lab.hold_lock();
    let ran = lab.tmp.path().join("ran");
    let repo = lab.repo();
    let t = Instant::now();
    let out = lab
        .command(&["--repo", repo.to_str().unwrap(), "--", "touch", ran.to_str().unwrap()])
        .env("ORCH_MERGE_LOCK_WAIT", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(75));
    assert!(t.elapsed() >= Duration::from_secs(1), "waited for the bound");
    assert!(!ran.exists(), "ran under a held lock");
    let r = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_MERGE_LOCK_WAIT", "1")]);
    assert_eq!(r.rc, 75, "{}", r.out);
    assert!(r.out.contains(".orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)"), "{}", r.out);
    assert!(!lab.merged_by_gh());
    // A holder killed with SIGKILL leaves no stale lock: the kernel releases the flock.
    kill(holder);
    let out = lab
        .command(&["--repo", repo.to_str().unwrap(), "--", "sh", "-c", "exit 7"])
        .env("ORCH_MERGE_LOCK_WAIT", "2")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7), "runs after a dead holder and keeps its status");
}

#[test]
fn cmd_runs_in_the_repo_root_also_when_given_a_linked_worktree() {
    let lab = Lab::new();
    let wt = lab.tmp.path().join("linked");
    git(&lab.repo(), &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()]);
    let out = lab.command(&["--repo", wt.to_str().unwrap(), "--", "pwd", "-P"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), lab.repo().canonicalize().unwrap().to_str().unwrap());
}

#[test]
fn every_gh_call_runs_in_the_repo_root_with_gh_repo_cleared() {
    let lab = Lab::new();
    lab.pr_branch(9, "feat/m", &[("m.txt", "m")]);
    let r = lab.merge_with(9, &["--allow-paths", "any"], &[("GH_REPO", "elsewhere/repo")]);
    assert_eq!(r.rc, 0, "{}", r.out);
    let env = read(&lab.stub().join("gh.env"));
    let mut lines: Vec<_> = env.lines().collect();
    lines.sort_unstable();
    lines.dedup();
    assert_eq!(lines, [format!("[] {}", lab.repo().canonicalize().unwrap().display())]);
}

#[test]
fn a_fresh_pr_merge_leaves_pr_and_lock_events() {
    let lab = Lab::new();
    lab.pr_branch(9, "feat/m", &[("m.txt", "m")]);
    let r = lab.merge_with(9, &["--allow-paths", "any"], &[]);
    assert_eq!(r.rc, 0, "{}", r.out);
    let head = lab.remote_head("feat/m");
    let merge: Vec<_> = lab.events("pr").into_iter().filter(|e| e["data"]["action"] == "merge").collect();
    assert_eq!(merge.len(), 1);
    assert_eq!((merge[0]["data"]["number"].as_u64(), merge[0]["data"]["head"].as_str(), merge[0]["data"]["ok"].as_bool()), (Some(9), Some(head.as_str()), Some(true)));
    assert_eq!(merge[0]["data"]["allowlist"], false, "any-paths mode");
    assert_eq!(merge[0]["idem"], format!("pr.merge:{}#9:{head}", lab.repo().canonicalize().unwrap().display()));
    let actions: Vec<_> = lab.events("lock").iter().filter(|e| e["data"]["name"] == "merge").map(|e| e["data"]["action"].as_str().unwrap().to_string()).collect();
    assert_eq!(actions, ["acquire", "release"]);
    assert!(lab.events("pr").iter().any(|e| e["data"]["action"] == "mergeable" && e["data"]["ok"] == true));
}

#[test]
fn a_rebase_leaves_update_and_checks_events() {
    let lab = Lab::new();
    lab.pr_branch(1, "feat/a", &[("a.txt", "a")]);
    lab.sibling_push("b.txt", "b");
    let r = lab.merge(1);
    assert_eq!(r.rc, 0, "{}", r.out);
    let new = lab.remote_head("feat/a");
    let evs = lab.events("pr");
    let find = |action: &str| evs.iter().find(|e| e["data"]["action"] == action).cloned().unwrap_or_else(|| panic!("no {action} event"));
    assert_eq!(find("update")["data"]["head"], new);
    assert_eq!(find("checks")["data"]["state"], "green");
}

#[test]
fn usage_errors_exit_2() {
    let lab = Lab::new();
    let out = lab.command(&[]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("need '<pr>'"));
    let out = lab.command(&["not-a-number"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn the_pr_may_come_with_repo_as_a_flag() {
    let lab = Lab::new();
    lab.pr_branch(5, "feat/h", &[("h.txt", "h")]);
    lab.approve(5, "feat/h");
    let repo = lab.repo();
    let out = lab.command(&["--repo", repo.to_str().unwrap(), "5", "--allow-paths", "any"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
}

// --- refusal table ---------------------------------------------------------------------

/// Exit code and refusal line of one scenario; sha and lab path normalized.
fn scenario(name: &str) -> (i32, String) {
    let lab = Lab::new();
    let mut holder = None;
    let env_extra: &[(&str, &str)] = match name {
        "behind-conflict" => {
            lab.pr_branch(1, "feat/c", &[("c.txt", "mine")]);
            lab.sibling_push("c.txt", "theirs");
            &[]
        }
        "red-ci" => {
            lab.pr_branch(1, "feat/c", &[("c.txt", "mine")]);
            lab.sibling_push("d.txt", "d");
            lab.flag("ci-red");
            &[]
        }
        "no-checks" => {
            lab.pr_branch(1, "feat/c", &[("c.txt", "mine")]);
            lab.sibling_push("d.txt", "d");
            lab.flag("ci-none");
            &[]
        }
        "red-verify" => {
            lab.pr_branch(1, "feat/c", &[("c.txt", "mine")]);
            lab.sibling_push("d.txt", "d");
            &[("ORCH_MERGE_REBASE_VERIFY", "false")]
        }
        "no-rebase-merges" => {
            lab.pr_branch(1, "feat/c", &[("c.txt", "mine")]);
            lab.flag("rebase-off");
            &[]
        }
        "lock-held" => {
            lab.pr_branch(1, "feat/c", &[("c.txt", "mine")]);
            holder = Some(lab.hold_lock());
            &[("ORCH_MERGE_LOCK_WAIT", "1")]
        }
        other => panic!("unknown scenario {other}"),
    };
    lab.approve(1, "feat/c");
    lab.clear_gh_log();
    let repo = lab.repo();
    let mut cmd = lab.command(&[repo.to_str().unwrap(), "1", "--allow-paths", "any"]);
    let out = cmd.envs(env_extra.iter().copied()).output().unwrap();
    if let Some(h) = holder {
        kill(h);
    }
    let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    let lab_path = lab.tmp.path().canonicalize().unwrap().display().to_string();
    let line = text
        .lines()
        .find(|l| l.starts_with("merge-lock: PR #1 not merged") || l.contains("still held"))
        .unwrap_or("")
        .replace(&lab_path, "<lab>");
    let mut norm = String::new();
    let mut run = 0;
    for c in line.chars() {
        run = if c.is_ascii_hexdigit() { run + 1 } else { 0 };
        norm.push(c);
        if run == 40 {
            norm.truncate(norm.len() - 40);
            norm.push_str("<sha>");
        }
    }
    (out.status.code().unwrap_or(-1), norm)
}

#[test]
fn every_refusal_has_its_exit_code_and_line() {
    if !have("perl") {
        return;
    }
    for (name, code, why) in [
        ("behind-conflict", 1, "PR #1 not merged: behind origin/develop and the rebase conflicts: the worker rebases by hand"),
        ("red-ci", 1, "PR #1 not merged: checks red on the rebased head <sha>"),
        ("no-checks", 1, "PR #1 not merged: checks none on the rebased head <sha>"),
        ("red-verify", 1, "PR #1 not merged: verify failed after rebase on origin/develop (exit 1, command `false`, log: <lab>/repo/.orch/merge-verify-pr1.log)"),
        ("no-rebase-merges", 1, "PR #1 not merged: the repo does not allow rebase merges (rebaseMergeAllowed=false)"),
        ("lock-held", 75, "<lab>/repo/.orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)"),
    ] {
        assert_eq!(scenario(name), (code, format!("merge-lock: {why}")), "{name}");
    }
}

// --- contention acceptance (PLAN-680 slice 4, #732) -------------------------------------------

/// `cdamux run` side of the lab: same repo, same `CDAMUX_HOME`, a `gh` that fails at once so a
/// drained worker never reaches the network. No tmux anywhere.
fn run_cmd(lab: &Lab, args: &[&str]) -> std::process::Output {
    let dead = lab.tmp.path().join("deadgh");
    std::fs::create_dir_all(&dead).unwrap();
    let gh = dead.join("gh");
    std::fs::write(&gh, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    Command::new(env!("CARGO_BIN_EXE_cdamux"))
        .args(args)
        .current_dir(lab.tmp.path())
        .envs(GIT_ENV)
        .env("PATH", format!("{}:{}", dead.display(), std::env::var("PATH").unwrap_or_default()))
        .env("CDAMUX_HOME", lab.home().join("cdamux"))
        .env("HOME", lab.home())
        .env("ORCH_QUEUE_POLL_SECS", "0.05")
        .env("ORCH_PROGRESS", "0")
        .env_remove("CDAMUX_AGENT_ID")
        .env_remove("ORCH_RUN_ID")
        .env_remove("GH_REPO")
        .output()
        .unwrap()
}

/// `cdamux proj locks --json`, rebuilt from the log alone when `fresh` (cache deleted first).
fn proj_locks(lab: &Lab, fresh: bool) -> String {
    if fresh {
        std::fs::remove_dir_all(lab.home().join("cdamux/proj")).ok();
    }
    String::from_utf8_lossy(&run_cmd(lab, &["proj", "locks", "--json"]).stdout).trim().to_string()
}

fn queued_jobs(lab: &Lab) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(lab.repo().join(".orch/queue"))
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// One repo, one clean `CDAMUX_HOME`: a run holds the run lock and a second run is queued, a
/// merge meets a held merge lock (waits, then 75), a PR behind the default branch is rebased and
/// merged, a meta PR inside the allowlist merges and one outside is refused. At the end the fold
/// of the log equals the lock and queue caches.
#[test]
fn contention_across_run_and_merge_on_one_repo() {
    if !have("perl") || !have("bash") {
        return;
    }
    let lab = Lab::new();
    let repo = lab.repo();
    let r = repo.to_str().unwrap();

    // 1. Two runs: the first holds the lock, the second is queued, then the drain runs it.
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "run-a");
    let held = run_cmd(&lab, &["run", "--repo", r, "--mode", "pr-fix", "--pr", "7", "--agent", "true"]);
    assert_eq!(held.status.code(), Some(75), "{}", String::from_utf8_lossy(&held.stderr));
    assert!(String::from_utf8_lossy(&held.stderr).contains("orch: lock held by run run-a ("));
    let queued = run_cmd(&lab, &["run", "--queue", "--max-parallel", "1", "--repo", r, "--mode", "pr-fix", "--pr", "7", "--agent", "true"]);
    assert_eq!(queued.status.code(), Some(0), "{}", String::from_utf8_lossy(&queued.stderr));
    assert!(String::from_utf8_lossy(&queued.stdout).starts_with("queued for run run-a (job "));
    let jobs = queued_jobs(&lab);
    assert_eq!(jobs.len(), 1);
    // While held and queued: the fold names the queued job, from the log alone.
    let mid = proj_locks(&lab, true);
    let v: Value = serde_json::from_str(&mid).unwrap();
    let repo_locks = v.as_object().unwrap().values().next().unwrap().clone();
    let keys: Vec<String> = repo_locks["queue"].as_object().unwrap().keys().map(|k| format!("{k}.json")).collect();
    assert_eq!(keys, jobs, "{mid}");
    assert_eq!(proj_locks(&lab, false), mid, "the cache equals the fold");

    // 2. A merge while another merge holds the lock: waits the bound, then 75, nothing merged.
    lab.pr_branch(1, "feat/behind", &[("a.txt", "a")]);
    lab.pr_branch(2, "feat/meta", &[("foam/board/c.md", "card")]);
    lab.pr_branch(3, "feat/mixed", &[("foam/board/d.md", "card"), ("skills/x.sh", "x")]);
    lab.approve(2, "feat/meta");
    let merge_holder = lab.hold_lock();
    let t = Instant::now();
    let r75 = lab.merge_with(1, &["--allow-paths", "any"], &[("ORCH_MERGE_LOCK_WAIT", "1")]);
    assert_eq!(r75.rc, 75, "{}", r75.out);
    assert!(t.elapsed() >= Duration::from_secs(1), "waited for the bound");
    assert!(!lab.merged_by_gh());
    kill(merge_holder);

    // 3. A PR behind the default branch: rebased, then merged on the new head.
    lab.sibling_push("b.txt", "b");
    let old = lab.remote_head("feat/behind");
    let ok = lab.merge(1);
    assert_eq!(ok.rc, 0, "{}", ok.out);
    assert_ne!(lab.remote_head("feat/behind"), old, "the branch was rebased");
    assert!(lab.develop_has("a.txt") && lab.develop_has("b.txt"));

    // 4. Meta PRs: one inside the allowlist merges, one outside is refused.
    let meta = lab.merge_with(2, &[], &[]);
    assert_eq!(meta.rc, 0, "{}", meta.out);
    assert!(lab.develop_has("foam/board/c.md"));
    let outside = lab.merge_with(3, &[], &[]);
    assert_eq!(outside.rc, 1, "{}", outside.out);
    assert!(outside.out.contains("outside ADR-016 allowlist"), "{}", outside.out);
    assert!(!lab.develop_has("foam/board/d.md"), "a refused PR is not merged");

    // 5. The holder goes away: the drain takes the run lock and runs the queued job.
    holder.kill().unwrap();
    holder.wait().unwrap();
    let drained = run_cmd(&lab, &["run", "drain", "--max-parallel", "1", "--repo", r]);
    assert_eq!(drained.status.code(), Some(0), "{}", String::from_utf8_lossy(&drained.stderr));
    assert!(String::from_utf8_lossy(&drained.stderr).contains("orch: queue: started #pr-7"));
    assert!(queued_jobs(&lab).is_empty());

    // 6. Nothing held, nothing queued; the fold of the log equals the caches, merge events included.
    let cached = proj_locks(&lab, false);
    assert_eq!(proj_locks(&lab, true), cached, "the fold of the log equals the caches");
    assert_eq!(cached, "{}", "no lock held, no job queued");
    let merge_locks: Vec<String> = lab.events("lock").iter().filter(|e| e["data"]["name"] == "merge").map(|e| e["data"]["action"].as_str().unwrap().to_string()).collect();
    let (acq, rel) = (merge_locks.iter().filter(|a| *a == "acquire").count(), merge_locks.iter().filter(|a| *a == "release").count());
    assert_eq!(acq, rel, "{merge_locks:?}");
    let merged: Vec<u64> = lab.events("pr").iter().filter(|e| e["data"]["action"] == "merge" && e["data"]["ok"] == true).map(|e| e["data"]["number"].as_u64().unwrap()).collect();
    assert_eq!(merged, [1, 2]);
}

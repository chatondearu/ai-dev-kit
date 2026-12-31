//! `cdamux run gate-batch` (slice 7 of #681, ADR-031): one verify gate for a batch of open PRs.
//! Same rules, verdict lines and exit codes as the former bash sprint gate (`orch_sprint_gate`, #635):
//! the PR heads are merged, in the order given, into `integration/<run id>` inside a throwaway
//! worktree, the gate runs once under a heavy slot (ADR-026), and a red gate is bisected one
//! prefix at a time. The default branch and the PR branches are never written: only the
//! integration branch is created, and `refs/remotes/origin/<pr branch>` may be refreshed.
//! Every path is canonicalised first (macOS temp dirs are symlinks; #711, #392).

use crate::run_prep::{checkout_kib, disk_check, free_kib, git, worktree_path};
use crate::task::{self, NewTask};
use crate::verify::{self, Level, VerifyEnv};
use serde_json::{json, Map};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const EXIT_FAIL: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_CONFLICT: u8 = 3;

/// `(head ref name, head oid)` of a PR; `gh pr view` in production.
pub type Head<'a> = &'a dyn Fn(u64) -> Result<(String, String), String>;

/// What the command prints: `out` to stdout, `err` to stderr, then exits with `code`.
#[derive(Debug, Default)]
pub struct Report {
    pub code: u8,
    pub out: Vec<String>,
    pub err: Vec<String>,
}

struct Stop(u8, String);

fn stop<T>(code: u8, msg: impl Into<String>) -> Result<T, Stop> {
    Err(Stop(code, msg.into()))
}

/// Head of a PR through `gh`, run from `repo`.
pub fn gh_head(repo: &Path) -> impl Fn(u64) -> Result<(String, String), String> + '_ {
    move |pr| {
        let out = Command::new("gh")
            .current_dir(repo)
            .args(["pr", "view", &pr.to_string(), "--json", "headRefName,headRefOid", "-q", r#".headRefName + " " + .headRefOid"#])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        match text.split_once(' ') {
            Some((n, o)) if out.status.success() => Ok((n.to_string(), o.to_string())),
            _ => Err(String::new()),
        }
    }
}

/// `integration/<run id>` for a valid id (`[A-Za-z0-9._-]+`), the branch of the run.
pub fn branch_of(run_id: &str) -> Result<String, String> {
    let ok = !run_id.is_empty() && run_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if ok { Ok(format!("integration/{run_id}")) } else { Err("gate: bad ORCH_RUN_ID".into()) }
}

/// The `task.*` events of a batch: one `integrate` task on lane `gate`, updated per bisect step.
/// The event log is fail-open: no task means no events, never a failed gate.
struct Track(Option<String>);

impl Track {
    fn new(repo: &Path, run_id: &str, prs: &[u64]) -> Self {
        let mut extra = Map::new();
        extra.insert("kind".into(), json!("integrate"));
        extra.insert("lane".into(), json!("gate"));
        extra.insert("prs".into(), json!(prs));
        let list: Vec<String> = prs.iter().map(|p| format!("#{p}")).collect();
        let t = NewTask {
            title: format!("gate-batch {}", list.join(" ")),
            run: Some(run_id.to_string()),
            repo: Some(repo.display().to_string()),
            extra,
            ..NewTask::default()
        };
        Track(task::create(t).ok())
    }

    fn update(&self, status: Option<&str>, message: &str) {
        let Some(id) = &self.0 else { return };
        let mut f = Map::new();
        if let Some(s) = status {
            f.insert("status".into(), json!(s));
        }
        f.insert("message".into(), json!(message));
        let _ = task::update(id, f);
    }

    fn finish(&self, res: &Result<u8, Stop>) {
        match res {
            Ok(0) => self.update(Some("done"), "gate green"),
            Ok(_) => self.update(Some("failed"), "gate red"),
            Err(Stop(_, msg)) => self.update(Some("failed"), msg),
        }
    }
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// A detached worktree that is removed when it goes out of scope, whatever the exit path.
struct Scratch<'a> {
    repo: &'a Path,
    dest: PathBuf,
}

impl Scratch<'_> {
    fn wipe(repo: &Path, dest: &Path) {
        let _ = git(repo, &["worktree", "remove", "--force", &dest.to_string_lossy()]);
        let _ = std::fs::remove_dir_all(dest);
        let _ = crate::prune_worktrees(repo, false);
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        Self::wipe(self.repo, &self.dest);
    }
}

enum Built<'a> {
    Ready(Scratch<'a>),
    /// Merging `pr` conflicted on `files`.
    Conflict(u64, Vec<String>),
    Setup(String),
}

struct Batch<'a> {
    repo: &'a Path,
    base: String,
    heads: Vec<(u64, String)>,
    dest: PathBuf,
    env: &'a VerifyEnv,
}

impl Batch<'_> {
    fn oid(&self, pr: u64) -> &str {
        self.heads.iter().find(|(n, _)| *n == pr).map_or("", |(_, o)| o)
    }

    /// Fresh worktree at the base with `prs` merged in order (`--no-ff`, never a rebase).
    fn build(&self, prs: &[u64]) -> Built<'_> {
        // A killed run leaves this path; it is ephemeral, so replace it.
        Scratch::wipe(self.repo, &self.dest);
        let min = std::env::var("ORCH_MIN_FREE_GIB").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(40);
        if let Err(e) = disk_check(free_kib(&self.dest), min, checkout_kib(self.repo), &self.dest) {
            return Built::Setup(e);
        }
        if let Some(parent) = self.dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let scratch = Scratch { repo: self.repo, dest: self.dest.clone() };
        if let Err(e) = git(self.repo, &["worktree", "add", "--detach", &self.dest.to_string_lossy(), &self.base]) {
            return Built::Setup(format!("gate: cannot create the worktree: {e}"));
        }
        for &pr in prs {
            let msg = format!("merge PR #{pr}");
            let merged = git(
                &self.dest,
                &["-c", "user.email=orch-gate@localhost", "-c", "user.name=orch gate", "merge", "--no-ff", "--no-edit", "-m", &msg, self.oid(pr)],
            );
            if merged.is_err() {
                let files = git(&self.dest, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
                let _ = git(&self.dest, &["merge", "--abort"]);
                return Built::Conflict(pr, files.lines().filter(|l| !l.is_empty()).map(String::from).collect());
            }
        }
        Built::Ready(scratch)
    }

    /// Exit code of the gate in `dest`; `Err` when it could not run (no verify command).
    fn gate(&self, dest: &Path, log: &Path) -> Result<i32, Stop> {
        match verify::run_with(dest, Level::Gate, self.env, log, false) {
            Ok(r) => Ok(r.rc),
            Err(e) => stop(EXIT_FAIL, format!("gate: {e}")),
        }
    }

    /// First PR of `merged` whose diff against the base touches one of `files`.
    fn partner(&self, files: &[String], merged: &[u64]) -> Option<u64> {
        merged.iter().copied().find(|&pr| {
            let touched = git(self.repo, &["diff", "--name-only", &self.base, self.oid(pr)]).unwrap_or_default();
            files.iter().any(|f| touched.lines().any(|l| l == f))
        })
    }

    /// Gate of the base plus `prs` in a throwaway worktree: `Ok(rc)`, or `Err` when the
    /// subset cannot be built.
    fn gate_subset(&self, prs: &[u64], log: &Path) -> Result<i32, Stop> {
        match self.build(prs) {
            Built::Ready(s) => self.gate(&s.dest, log),
            Built::Conflict(pr, _) => stop(EXIT_FAIL, format!("gate: bisect could not build the subset including PR #{pr}")),
            Built::Setup(e) => stop(EXIT_FAIL, e),
        }
    }
}

/// Fetch `refs/heads/<name>` when the head oid is not local; `+` so a rewritten branch
/// replaces the remote-tracking ref. Refspec-like names (colon, `..`, leading dash) are refused.
fn resolve_pr(repo: &Path, pr: u64, head: Head) -> Result<String, Stop> {
    let Ok((name, oid)) = head(pr) else { return stop(EXIT_FAIL, format!("gate: cannot resolve PR #{pr}")) };
    if oid.len() != 40 || !oid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return stop(EXIT_FAIL, format!("gate: bad head oid for PR #{pr}"));
    }
    let local = || git(repo, &["cat-file", "-e", &format!("{oid}^{{commit}}")]).is_ok();
    if !local() {
        let safe = !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
            && !name.contains("..")
            && !name.starts_with('-')
            && !name.ends_with('/');
        if !safe {
            return stop(EXIT_FAIL, format!("gate: bad head ref for PR #{pr}"));
        }
        if git(repo, &["fetch", "-q", "origin", &format!("+refs/heads/{name}:refs/remotes/origin/{name}")]).is_err() {
            return stop(EXIT_FAIL, format!("gate: fetch PR #{pr} ({name}) failed"));
        }
        if !local() {
            return stop(EXIT_FAIL, format!("gate: fetch PR #{pr} ({name}) did not bring {oid}"));
        }
    }
    Ok(oid)
}

/// Commit the batch is built on: fetched `origin/<default>`, else (no origin) the current branch.
fn base_sha(repo: &Path) -> Result<String, Stop> {
    let has_origin = git(repo, &["remote", "get-url", "origin"]).is_ok();
    let base = crate::worktree::resolve_spawn_base(repo);
    match (has_origin, base.warning) {
        (true, Some(w)) => return stop(EXIT_FAIL, format!("gate: {w}")),
        (false, _) if base.rev == "HEAD" => {
            return stop(EXIT_FAIL, "gate: cannot resolve a base branch (no origin, detached HEAD)");
        }
        _ => {}
    }
    git(repo, &["rev-parse", &format!("{}^{{commit}}", base.rev)]).or_else(|e| stop(EXIT_FAIL, format!("gate: {e}")))
}

/// Build `integration/<run id>`, run the gate once, bisect on red. `0` all pass, `1` a PR or
/// the base failed, `2` usage, `3` conflict (stderr names the pair, no verdicts).
pub fn run(repo: &Path, prs: &[u64], run_id: &str, env: &VerifyEnv, head: Head) -> Report {
    let mut rep = Report::default();
    rep.code = match go(repo, prs, run_id, env, head, &mut rep) {
        Ok(code) => code,
        Err(Stop(code, msg)) => {
            rep.err.push(msg);
            code
        }
    };
    rep
}

fn go(repo: &Path, prs: &[u64], run_id: &str, env: &VerifyEnv, head: Head, rep: &mut Report) -> Result<u8, Stop> {
    if prs.is_empty() {
        return stop(EXIT_USAGE, "gate: need at least one PR");
    }
    if let Some(dup) = prs.iter().enumerate().find_map(|(i, p)| prs[..i].contains(p).then_some(p)) {
        return stop(EXIT_USAGE, format!("gate: duplicate PR #{dup}"));
    }
    let branch = branch_of(run_id).or_else(|e| stop(EXIT_USAGE, e))?;
    let repo = canonical(repo);
    if git(&repo, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() {
        return stop(EXIT_FAIL, format!("gate: branch {branch} already exists"));
    }
    let base = base_sha(&repo)?;
    let heads = prs.iter().map(|&n| resolve_pr(&repo, n, head).map(|o| (n, o))).collect::<Result<Vec<_>, _>>()?;
    let b = Batch { repo: &repo, base, heads, dest: worktree_path(&repo, "gate", run_id), env };
    let track = Track::new(&repo, run_id, prs);
    track.update(Some("running"), &format!("merging into {branch}"));
    let res = gate_run(&b, prs, &branch, &track, rep);
    track.finish(&res);
    res
}

fn gate_run(b: &Batch, prs: &[u64], branch: &str, track: &Track, rep: &mut Report) -> Result<u8, Stop> {
    let repo = b.repo;
    let (rc, tip) = match b.build(prs) {
        Built::Ready(s) => {
            let rc = b.gate(&s.dest, &repo.join(".orch/gate-verify.log"))?;
            let tip = git(&s.dest, &["rev-parse", "HEAD"]).or_else(|e| stop(EXIT_FAIL, format!("gate: {e}")))?;
            (rc, tip)
        }
        Built::Conflict(pr, files) => {
            let at = prs.iter().position(|&p| p == pr).unwrap_or(0);
            // Fall back to the previous PR (or the base) when no earlier diff names the file.
            let partner = b.partner(&files, &prs[..at]).or_else(|| prs[..at].last().copied());
            return match partner {
                Some(p) => stop(EXIT_CONFLICT, format!("conflict: PR #{p} #{pr}")),
                None => stop(EXIT_CONFLICT, format!("conflict: PR #{pr} base")),
            };
        }
        Built::Setup(e) => return stop(EXIT_FAIL, e),
    };
    git(repo, &["branch", branch, &tip]).or_else(|e| stop(EXIT_FAIL, format!("gate: {e}")))?;
    rep.out.push(format!("integration: {branch}"));
    let verdict = |rep: &mut Report, pr: u64, v: &str| rep.out.push(format!("verdict PR #{pr} {v}"));
    if rc == 0 {
        prs.iter().for_each(|&p| verdict(rep, p, "pass"));
        return Ok(0);
    }

    // Red: the base alone, then the base plus the good PRs so far plus each PR in turn.
    track.update(None, "gate red; bisecting");
    if b.gate_subset(&[], &repo.join(".orch/gate-base.log"))? != 0 {
        track.update(None, "bisect base fail");
        rep.err.push("gate: base failed".into());
        prs.iter().for_each(|&p| verdict(rep, p, "unknown"));
        return Ok(EXIT_FAIL);
    }
    let mut good: Vec<u64> = Vec::new();
    let mut failed = false;
    for &pr in prs {
        let subset: Vec<u64> = good.iter().copied().chain([pr]).collect();
        if b.gate_subset(&subset, &repo.join(format!(".orch/gate-pr-{pr}.log")))? == 0 {
            good.push(pr);
            verdict(rep, pr, "pass");
            track.update(None, &format!("bisect PR #{pr} pass"));
        } else {
            failed = true;
            verdict(rep, pr, "fail");
            track.update(None, &format!("bisect PR #{pr} fail"));
        }
    }
    if !failed {
        rep.err.push("gate: the batch failed but every PR passes with the ones before it; run it again".into());
    }
    Ok(EXIT_FAIL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempHome;

    /// A repo whose `verify-gate` appends to `<log>` and fails when a `BROKEN` file exists.
    struct Lab {
        _home: TempHome,
        dir: tempfile::TempDir,
    }

    impl Lab {
        fn new() -> Self {
            let home = TempHome::new();
            std::env::set_var("ORCH_MIN_FREE_GIB", "0");
            let dir = tempfile::tempdir().unwrap();
            let lab = Lab { _home: home, dir };
            let r = lab.repo();
            std::fs::create_dir_all(r.join("scripts")).unwrap();
            std::fs::write(
                r.join("scripts/gate.sh"),
                "#!/bin/bash\nprintf '%s\\n' \"$(git rev-parse --show-toplevel)\" >>\"$1.wt\"\nprintf 'x\\n' >>\"$1\"\n[ ! -f BROKEN ]\n",
            )
            .unwrap();
            std::fs::write(r.join("AGENTS.md"), format!("verify-gate: bash scripts/gate.sh {}\n", lab.log().display())).unwrap();
            std::fs::write(r.join("README"), "base\n").unwrap();
            for a in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"], &["add", "-A"], &["commit", "-qm", "init"]] {
                git(&r, a).unwrap();
            }
            lab
        }

        fn repo(&self) -> PathBuf {
            self.dir.path().join("repo")
        }

        fn log(&self) -> PathBuf {
            self.dir.path().join("gate.log")
        }

        /// Branch `pr-<n>` from main holding `file` = `body`.
        fn pr(&self, n: u64, file: &str, body: &str) {
            let r = self.repo();
            git(&r, &["checkout", "-q", "-B", &format!("pr-{n}"), "main"]).unwrap();
            std::fs::write(r.join(file), body).unwrap();
            git(&r, &["add", "-A"]).unwrap();
            git(&r, &["commit", "-qm", &format!("pr {n}")]).unwrap();
            git(&r, &["checkout", "-q", "main"]).unwrap();
        }

        fn gate(&self, repo: &Path, prs: &[u64], id: &str) -> Report {
            let r = self.repo();
            let head = |n: u64| git(&r, &["rev-parse", &format!("pr-{n}")]).map(|o| (format!("pr-{n}"), o));
            run(repo, prs, id, &VerifyEnv::default(), &head)
        }

        fn runs(&self) -> usize {
            std::fs::read_to_string(self.log()).map_or(0, |t| t.lines().count())
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            std::env::remove_var("ORCH_MIN_FREE_GIB");
        }
    }

    fn rev(r: &Path, spec: &str) -> String {
        git(r, &["rev-parse", spec]).unwrap()
    }

    #[test]
    fn green_batch_runs_one_gate_and_leaves_the_default_branch() {
        let lab = Lab::new();
        lab.pr(1, "one.txt", "1");
        lab.pr(2, "two.txt", "2");
        let r = lab.repo();
        let main = rev(&r, "main");
        // Reached through a symlink, as a macOS temp dir is: every path must be canonical.
        let link = lab.dir.path().join("link");
        std::os::unix::fs::symlink(&r, &link).unwrap();
        let rep = lab.gate(&link, &[1, 2], "g1");
        assert_eq!((rep.code, rep.err.len()), (0, 0), "{:?}", rep.err);
        assert_eq!(rep.out, ["integration: integration/g1", "verdict PR #1 pass", "verdict PR #2 pass"]);
        assert_eq!(lab.runs(), 1, "one gate run");
        let events = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
        assert_eq!(crate::task::Tasks::fold(&events).tasks.values().next().unwrap().status, "done");
        assert_eq!(rev(&r, "main"), main);
        assert_eq!(git(&r, &["branch", "--show-current"]).unwrap(), "main");
        assert_eq!(rev(&r, "integration/g1^2"), rev(&r, "pr-2"));
        assert_eq!(rev(&r, "integration/g1^1^2"), rev(&r, "pr-1"));
        assert_eq!(git(&r, &["worktree", "list"]).unwrap().lines().count(), 1, "worktree removed");
        let wt = std::fs::read_to_string(format!("{}.wt", lab.log().display())).unwrap();
        let want = canonical(&r).join(".orch/worktrees/");
        assert!(wt.lines().all(|l| Path::new(l).starts_with(&want)), "{wt} not under {}", want.display());
    }

    #[test]
    fn red_batch_names_the_failing_pr() {
        let lab = Lab::new();
        lab.pr(1, "a.txt", "a");
        lab.pr(2, "BROKEN", "boom");
        lab.pr(3, "c.txt", "c");
        let rep = lab.gate(&lab.repo(), &[1, 2, 3], "r1");
        assert_eq!(rep.code, 1);
        assert_eq!(rep.out, ["integration: integration/r1", "verdict PR #1 pass", "verdict PR #2 fail", "verdict PR #3 pass"]);
        assert!((2..=6).contains(&lab.runs()), "bisect runs the gate again: {}", lab.runs());
        // `task.create kind=integrate lane=gate`, then one `task.update` per bisect step.
        let events = crate::log::read_since(&crate::log::log_dir().unwrap(), 0);
        let creates: Vec<_> = events.iter().filter(|e| e["type"] == "task.create").collect();
        assert_eq!(creates.len(), 1);
        assert_eq!((creates[0]["data"]["kind"].as_str(), creates[0]["data"]["lane"].as_str()), (Some("integrate"), Some("gate")));
        let msgs: Vec<&str> = events.iter().filter(|e| e["type"] == "task.update").filter_map(|e| e["data"]["message"].as_str()).collect();
        for step in ["bisect PR #1 pass", "bisect PR #2 fail", "bisect PR #3 pass"] {
            assert!(msgs.contains(&step), "{step} missing in {msgs:?}");
        }
        let tasks = crate::task::Tasks::fold(&events);
        assert_eq!(tasks.tasks.values().next().unwrap().status, "failed");
    }

    #[test]
    fn red_base_is_not_blamed_on_a_pr() {
        let lab = Lab::new();
        let r = lab.repo();
        std::fs::write(r.join("BROKEN"), "").unwrap();
        git(&r, &["add", "-A"]).unwrap();
        git(&r, &["commit", "-qm", "broken base"]).unwrap();
        lab.pr(1, "a.txt", "a");
        let rep = lab.gate(&r, &[1], "b1");
        assert_eq!(rep.code, 1);
        assert_eq!(rep.out, ["integration: integration/b1", "verdict PR #1 unknown"]);
        assert_eq!(rep.err, ["gate: base failed"]);
    }

    #[test]
    fn conflict_names_the_pair_and_skips_the_gate() {
        let lab = Lab::new();
        lab.pr(1, "README", "left\n");
        lab.pr(2, "other.txt", "o");
        lab.pr(3, "README", "right\n");
        let rep = lab.gate(&lab.repo(), &[1, 2, 3], "c1");
        assert_eq!((rep.code, rep.out.len()), (3, 0));
        assert_eq!(rep.err, ["conflict: PR #1 #3"]);
        assert_eq!(lab.runs(), 0);
        assert!(git(&lab.repo(), &["show-ref", "--verify", "--quiet", "refs/heads/integration/c1"]).is_err());
        assert_eq!(git(&lab.repo(), &["worktree", "list"]).unwrap().lines().count(), 1);
        // The first PR conflicting with the base is named against the base. `TempHome` holds a
        // global lock, so the first lab must be gone before the second starts.
        drop(lab);
        let lab = Lab::new();
        lab.pr(1, "README", "left\n");
        let r = lab.repo();
        std::fs::write(r.join("README"), "moved\n").unwrap();
        git(&r, &["commit", "-qam", "base moves"]).unwrap();
        // README changed on both sides since pr-1 branched.
        assert_eq!(lab.gate(&r, &[1], "c2").err, ["conflict: PR #1 base"]);
    }

    #[test]
    fn usage_errors_exit_2() {
        let lab = Lab::new();
        let r = lab.repo();
        assert_eq!(lab.gate(&r, &[], "u").code, EXIT_USAGE);
        assert_eq!(lab.gate(&r, &[1, 1], "u").err, ["gate: duplicate PR #1"]);
        assert_eq!(lab.gate(&r, &[1], "bad/id").err, ["gate: bad ORCH_RUN_ID"]);
        lab.pr(1, "a", "a");
        lab.gate(&r, &[1], "dup");
        assert_eq!(lab.gate(&r, &[1], "dup").err, ["gate: branch integration/dup already exists"]);
    }

    #[test]
    fn the_disk_guard_refuses_before_any_worktree() {
        let lab = Lab::new();
        lab.pr(1, "a", "a");
        std::env::set_var("ORCH_MIN_FREE_GIB", "999999999");
        let rep = lab.gate(&lab.repo(), &[1], "d1");
        assert_eq!(rep.code, 1);
        assert!(rep.err[0].contains("cdamux worker clean"), "{:?}", rep.err);
        assert_eq!(lab.runs(), 0);
        assert!(git(&lab.repo(), &["show-ref", "--verify", "--quiet", "refs/heads/integration/d1"]).is_err());
    }

    #[test]
    fn a_head_missing_locally_is_fetched_from_origin() {
        let lab = Lab::new();
        let r = lab.repo();
        let origin = lab.dir.path().join("origin.git");
        git(lab.dir.path(), &["init", "-q", "--bare", "-b", "main", &origin.to_string_lossy()]).unwrap();
        git(&r, &["remote", "add", "origin", &origin.to_string_lossy()]).unwrap();
        git(&r, &["push", "-q", "origin", "main"]).unwrap();
        lab.pr(9, "nine.txt", "9");
        git(&r, &["push", "-q", "origin", "pr-9"]).unwrap();
        let nine = rev(&r, "pr-9");
        // A clone that never saw pr-9.
        let local = lab.dir.path().join("local");
        git(lab.dir.path(), &["clone", "-q", "--no-local", "--single-branch", "--branch", "main", &origin.to_string_lossy(), &local.to_string_lossy()]).unwrap();
        assert!(git(&local, &["cat-file", "-e", &format!("{nine}^{{commit}}")]).is_err());
        let head = |_: u64| Ok(("pr-9".to_string(), nine.clone()));
        let rep = run(&local, &[9], "f1", &VerifyEnv::default(), &head);
        assert_eq!((rep.code, rep.out.last().map(String::as_str)), (0, Some("verdict PR #9 pass")), "{:?}", rep.err);
        assert_eq!(rev(&local, "integration/f1^2"), nine);
        let r = local;
        let bad = |_: u64| Ok(("a:b".to_string(), "1".repeat(40)));
        assert_eq!(run(&r, &[9], "f2", &VerifyEnv::default(), &bad).err, ["gate: bad head ref for PR #9"]);
        let short = |_: u64| Ok(("a".to_string(), "abc".to_string()));
        assert_eq!(run(&r, &[9], "f3", &VerifyEnv::default(), &short).err, ["gate: bad head oid for PR #9"]);
    }
}

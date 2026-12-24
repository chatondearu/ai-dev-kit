//! `cdamux run` run lock, job queue and drain end to end (PLAN-680 slice 2, #730): exit 75 on a
//! lock held by a foreign process, `--queue`, `cdamux run drain` running the queued job, and
//! `proj locks` rebuilt from the log. The holder locks the same files. Every command runs in a temp repo and a temp
//! `CDAMUX_HOME`: never the real repo's lock.

use cdamux_core::hermetic::Command;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "common/run_lock.rs"]
mod run_lock;

fn have(bin: &str) -> bool {
    Command::new("sh").args(["-c", &format!("command -v {bin}")]).output().is_ok_and(|o| o.status.success())
}

struct Lab {
    root: tempfile::TempDir,
    stub: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("repo/.orch")).unwrap();
        // A `gh` that fails at once: a drained pr-fix worker must never reach the network.
        let stub = root.path().join("stub");
        std::fs::create_dir_all(&stub).unwrap();
        let gh = stub.join("gh");
        std::fs::write(&gh, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        Self { root, stub }
    }

    fn repo(&self) -> PathBuf {
        self.root.path().join("repo")
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn cdamux(&self, args: &[&str]) -> Output {
        self.cdamux_frontier(args, false)
    }

    /// `frontier`: leave `ORCH_FRONTIER` unset, so the `Blocked by:` gate runs.
    fn cdamux_frontier(&self, args: &[&str], frontier: bool) -> Output {
        let path = format!("{}:{}", self.stub.display(), std::env::var("PATH").unwrap_or_default());
        let mut c = Command::new(env!("CARGO_BIN_EXE_cdamux"));
        c.args(args)
            .env("CDAMUX_HOME", self.home())
            .env("HOME", self.root.path())
            .env("PATH", path)
            .env("ORCH_QUEUE_POLL_SECS", "0.05")
            .env_remove("CDAMUX_AGENT_ID")
            .env_remove("ORCH_RUN_ID")
            .env_remove("GH_REPO")
            // The failing `gh` stub would hold every numeric issue.
            .env("ORCH_FRONTIER", "0")
            .current_dir(self.root.path());
        if frontier {
            c.env_remove("ORCH_FRONTIER");
        }
        c.output().unwrap()
    }

    /// A `gh` that knows one open blocker: #42 is `Blocked by: #12`, and #12 is open.
    fn blocker_gh(&self) {
        let gh = self.stub.join("gh");
        let script = "#!/bin/sh\ncase \"$*\" in\n  *nameWithOwner*) echo o/r ;;\n  *\"issue view 12 \"*state*) echo OPEN ;;\n  *\"issue view 42 \"*body*) echo '{\"body\":\"Blocked by: #12\"}' ;;\n  *) exit 1 ;;\nesac\n";
        std::fs::write(gh, script).unwrap();
    }
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn jobs(repo: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(repo.join(".orch/queue"))
        .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn a_second_run_exits_75_naming_the_foreign_holder_and_starts_nothing() {
    if !have("perl") {
        return;
    }
    let lab = Lab::new();
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "bash-run");
    let out = lab.cdamux(&["run", "--repo", lab.repo().to_str().unwrap(), "--mode", "pr-fix", "--pr", "5", "--agent", "true"]);
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    assert!(stderr(&out).contains("orch: lock held by run bash-run ("), "{}", stderr(&out));
    assert!(jobs(&lab.repo()).is_empty(), "no --queue: nothing queued");
}

/// The ship pipeline merges and cleans up, so an issue run takes the run lock like pr-fix:
/// exit 75 on a held lock, or a `ready-pickup` job with `--queue`.
#[test]
fn an_issue_run_exits_75_on_a_held_lock_and_queues_a_ready_pickup_job() {
    if !have("perl") {
        return;
    }
    let lab = Lab::new();
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "bash-run");
    let repo = lab.repo();
    let r = repo.to_str().unwrap();
    let held = lab.cdamux(&["run", "--repo", r, "--issue", "42", "--agent", "true"]);
    assert_eq!(held.status.code(), Some(75), "{}", stderr(&held));
    assert!(stderr(&held).contains("orch: lock held by run bash-run ("), "{}", stderr(&held));
    assert!(jobs(&repo).is_empty(), "no --queue: nothing queued");

    let out = lab.cdamux(&["run", "--queue", "--force-clean", "--repo", r, "--issue", "42", "--agent", "true"]);
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("queued for run bash-run (job "), "{}", stdout(&out));
    let queued = jobs(&repo);
    assert_eq!(queued.len(), 1);
    let job: Value = serde_json::from_str(&std::fs::read_to_string(repo.join(".orch/queue").join(&queued[0])).unwrap()).unwrap();
    assert_eq!((job["mode"].as_str(), job["issues"][0].as_str(), job["env"]["ORCH_AGENT"].as_str()), (Some("ready-pickup"), Some("42"), Some("true")));
    // `--force-clean` travels as env: the drained worker reads it back (`run_cli.rs`).
    assert_eq!(job["env"]["ORCH_FORCE_CLEAN"].as_str(), Some("1"), "{job}");
}

/// With `GH_REPO` unset the drain resolves the repo through `gh`: a queued job with an open
/// blocker starts no worker (#918); `ORCH_FRONTIER=0` still disables the gate.
#[test]
fn a_drained_job_with_an_open_blocker_is_held_without_gh_repo() {
    if !have("perl") {
        return;
    }
    let lab = Lab::new();
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "bash-run");
    let repo = lab.repo();
    let r = repo.to_str().unwrap();
    let out = lab.cdamux(&["run", "--queue", "--repo", r, "--issue", "42", "--agent", "true"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    holder.kill().unwrap();
    holder.wait().unwrap();

    lab.blocker_gh();
    let drained = lab.cdamux_frontier(&["run", "drain", "--max-parallel", "1", "--repo", r], true);
    assert!(stderr(&drained).contains("orch: queue: holding #42 (blocked by open #12)"), "{}", stderr(&drained));
    assert!(!stderr(&drained).contains("started #42"), "{}", stderr(&drained));
}

/// The drain's child inherits the default guard, which cannot launch a run agent: the job is
/// kept and the drain says why.
#[test]
fn a_drain_refused_by_the_guard_keeps_the_job_and_exits_non_zero() {
    if !have("perl") {
        return;
    }
    let lab = Lab::new();
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "bash-run");
    let repo = lab.repo();
    let r = repo.to_str().unwrap();
    let out = lab.cdamux(&["run", "--queue", "--repo", r, "--issue", "42", "--agent", "true"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    holder.kill().unwrap();
    holder.wait().unwrap();
    let queued = jobs(&repo);

    let drained = lab.cdamux(&["run", "drain", "--max-parallel", "1", "--repo", r]);
    assert_eq!(drained.status.code(), Some(1), "{}", stderr(&drained));
    assert!(stderr(&drained).contains("infra: agent did not start: "), "{}", stderr(&drained));
    assert_eq!(jobs(&repo), queued, "the job is still queued");
}

/// No agent CLI on `PATH`: a drain child exits 78, so its job is kept; a direct run exits 2.
#[test]
fn an_unresolved_client_is_a_refused_launch_for_a_drain_child() {
    let lab = Lab::new();
    let repo = lab.repo();
    let r = repo.to_str().unwrap();
    for target in [&["--mode", "pr-fix", "--pr", "1"][..], &["--issue", "1"]] {
        for (under, code) in [(&["--under-run", "x"][..], 78), (&[], 2)] {
            let out = Command::new(env!("CARGO_BIN_EXE_cdamux"))
                .args(["run", "--repo", r])
                .args(under)
                .args(target)
                .env("CDAMUX_HOME", lab.home())
                .env("HOME", lab.root.path())
                .env("PATH", &lab.stub)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(code), "{target:?}: {}", stderr(&out));
        }
    }
}

/// I3 (#960): without `--agent` or `ORCH_AGENT`, pr-fix resolves the client like any run, and the
/// queued job carries it, so it cannot fail later for lack of one.
#[test]
fn a_queued_pr_fix_job_carries_the_client_resolved_at_launch() {
    if !have("perl") {
        return;
    }
    let lab = Lab::new();
    // A fake `claude`, first on PATH: the job never runs, the lock is held.
    cdamux_core::hermetic::write_exe(&lab.stub.join("claude"), "#!/bin/sh\nexit 1\n");
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "bash-run");
    let repo = lab.repo();
    let out = lab.cdamux(&["run", "--queue", "--repo", repo.to_str().unwrap(), "--mode", "pr-fix", "--pr", "58"]);
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let queued = jobs(&repo);
    let job: Value = serde_json::from_str(&std::fs::read_to_string(repo.join(".orch/queue").join(&queued[0])).unwrap()).unwrap();
    let agent = job["env"]["ORCH_AGENT"].as_str().unwrap_or_default();
    assert!(!agent.is_empty(), "{job}");
}

#[test]
fn queue_flag_queues_for_the_holder_and_a_drain_runs_the_job() {
    if !have("perl") || !have("jq") {
        return;
    }
    let lab = Lab::new();
    let mut holder = run_lock::hold_run_lock(&lab.repo(), "bash-run");
    let repo = lab.repo();
    let r = repo.to_str().unwrap();
    let out = lab.cdamux(&["run", "--queue", "--max-parallel", "1", "--repo", r, "--mode", "pr-fix", "--pr", "58", "--agent", "true"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("queued for run bash-run (job "), "{}", stdout(&out));
    let queued = jobs(&repo);
    assert_eq!(queued.len(), 1);
    let job: Value = serde_json::from_str(&std::fs::read_to_string(repo.join(".orch/queue").join(&queued[0])).unwrap()).unwrap();
    assert_eq!((job["mode"].as_str(), job["pr"].as_str(), job["env"]["ORCH_AGENT"].as_str()), (Some("pr-fix"), Some("58"), Some("true")));

    // The lock is still held: a drain refuses with 75 and the job stays.
    let held = lab.cdamux(&["run", "drain", "--repo", r]);
    assert_eq!(held.status.code(), Some(75), "{}", stderr(&held));
    assert_eq!(jobs(&repo).len(), 1);

    // proj locks: the queued job, from the log alone (no snapshot written yet).
    let locks = lab.cdamux(&["proj", "locks", "--json"]);
    let v: Value = serde_json::from_str(&stdout(&locks)).unwrap();
    let key = std::fs::canonicalize(&repo).unwrap().display().to_string();
    let q = v.as_object().unwrap().values().next().map(|l| l["queue"].clone()).unwrap_or_default();
    assert_eq!(q.as_object().map(|o| o.len()), Some(1), "projection of {key}: {v}");
    assert_eq!(q.as_object().unwrap().keys().next().map(|k| format!("{k}.json")), Some(queued[0].clone()));
    let same = lab.cdamux(&["proj", "locks", "--json"]);
    std::fs::remove_dir_all(lab.home().join("proj")).ok();
    assert_eq!(stdout(&lab.cdamux(&["proj", "locks", "--json"])), stdout(&same), "same after the cache is deleted");

    // The holder goes away: a drain takes the lock and runs the job (the worker fails at once on
    // the gh stub), reports it and leaves the queue empty.
    holder.kill().unwrap();
    holder.wait().unwrap();
    let drained = lab.cdamux(&["run", "drain", "--max-parallel", "1", "--repo", r]);
    assert_eq!(drained.status.code(), Some(0), "{}", stderr(&drained));
    assert!(stderr(&drained).contains("orch: queue: started #pr-58"), "{}", stderr(&drained));
    assert!(stdout(&drained).contains("summary #pr-58 blocked"), "{}", stdout(&drained));
    assert!(jobs(&repo).is_empty(), "job gone after the last worker ended");
    let after = lab.cdamux(&["proj", "locks"]);
    assert_eq!(stdout(&after).trim(), "", "nothing held, nothing queued: {}", stdout(&after));
}

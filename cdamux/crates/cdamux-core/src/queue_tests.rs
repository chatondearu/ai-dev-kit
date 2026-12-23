//! Unit tests of the job queue: the cases of `tests/test_lock_queue.sh` (PLAN-549) that sit
//! below the launcher, plus both directions of the bash/Rust file compatibility.

use super::*;
use crate::hermetic::Command;
use crate::paths::TempHome;
use std::sync::Mutex;

/// Lines sent to requesters: `(to, kind, text)`. Global (the drain runs on another thread);
/// every test holds `TempHome`, which serialises them.
pub static SENT: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

pub fn record(to: &str, kind: &str, text: &str) {
    SENT.lock().unwrap().push((to.into(), kind.into(), text.into()));
}

/// Kinds of the lines to `to` whose text contains `needle`, comma-joined.
pub fn kinds(to: &str, needle: &str) -> String {
    let s = SENT.lock().unwrap();
    s.iter().filter(|(t, _, x)| t == to && x.contains(needle)).map(|(_, k, _)| k.as_str()).collect::<Vec<_>>().join(",")
}

pub fn queue(repo: &Path) -> Queue {
    SENT.lock().unwrap().clear();
    Queue::new(repo).with_sender(record)
}

pub fn mkjob(path: &Path, id: &str, mode: &str, issues: &[&str], pr: &str, req: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let v = json!({"id": id, "created": "x", "mode": mode, "issues": issues, "pr": pr, "requester": req, "env": {}});
    fs::write(path, format!("{v}\n")).unwrap();
}

pub fn no_held(_: &Path, _: &[String]) -> Vec<(String, String)> {
    vec![]
}

pub fn spec(mode: &str, pr: &str, req: &str, issues: &[&str]) -> JobSpec {
    JobSpec { mode: mode.into(), pr: pr.into(), requester: req.into(), env: BTreeMap::new(), issues: issues.iter().map(|s| s.to_string()).collect() }
}

pub fn queue_events() -> Vec<Value> {
    let dir = log::log_dir().unwrap();
    log::read_since(&dir, 0).into_iter().filter(|e| e["type"] == "queue").collect()
}

fn lib_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../skills/core/cda-dev/scripts/lib")
}

fn have(bin: &str) -> bool {
    Command::new("sh").args(["-c", &format!("command -v {bin}")]).output().is_ok_and(|o| o.status.success())
}

#[test]
fn enqueue_writes_one_valid_job_and_refuses_bad_input() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let mut s = spec("ready-pickup", "", "a-req", &["11", "12"]);
    s.env.insert("ORCH_MAX_ITER".into(), "2".into());
    let id = q.enqueue(&s).unwrap();
    let file = q.dir().join(format!("{id}.json"));
    let v: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!((v["issues"].clone(), v["requester"].clone()), (json!(["11", "12"]), json!("a-req")));
    assert_eq!(v["env"], json!({"ORCH_MAX_ITER": "2"}));
    assert!(!fs::read_dir(q.dir()).unwrap().flatten().any(|e| name_of(&e.path()).starts_with(".tmp")), "no temp file left");

    let mut run_var = spec("ready-pickup", "", "a-req", &["11"]);
    run_var.env.insert("ORCH_RUN_ID".into(), "x".into());
    assert!(q.enqueue(&run_var).is_err(), "run vars are not job env");
    assert!(q.enqueue(&spec("intake", "", "a-req", &["11"])).is_err(), "unknown mode");
    assert!(q.enqueue(&spec("pr-fix", "abc", "a-req", &[])).is_err(), "non-numeric PR");
    assert!(q.enqueue(&spec("ready-pickup", "", "a-req", &["../x"])).is_err(), "path-like issue id");
    assert_eq!(q.list().len(), 1);
    let ev = queue_events();
    assert_eq!((ev.len(), ev[0]["data"]["action"].clone()), (1, json!("enqueue")));
    assert_eq!(ev[0]["data"]["job"]["id"], json!(id));
}

#[test]
fn invalid_job_goes_to_bad_is_reported_once_and_never_runs() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let d = q.dir();
    mkjob(&d.join("20261211T000000Z-0000abcd.json"), "20261211T000000Z-0000abcd", "ready-pickup", &["../x"], "", "a-bad");
    let with_env = r#"{"id":"20261211T000000Z-0000abce","created":"x","mode":"ready-pickup","issues":["5"],"pr":"","requester":"a-bad","env":{"LD_PRELOAD":"/x.so"}}"#;
    fs::write(d.join("20261211T000000Z-0000abce.json"), with_env).unwrap();
    // The file name must also be the job id.
    mkjob(&d.join("20261211T000000Z-0000abcf.json"), "20261211T000000Z-0000abc0", "ready-pickup", &["5"], "", "a-bad");
    assert_eq!(q.take("run-unit", &[], no_held), None);
    for n in ["abcd", "abce", "abcf"] {
        assert!(d.join(format!("bad/20261211T000000Z-0000{n}.json")).is_file(), "{n} moved to bad/");
    }
    assert_eq!(kinds("a-bad", "rejected"), "error,error,error");
    assert!(q.list().is_empty());
    assert_eq!(queue_events().iter().filter(|e| e["data"]["action"] == "drop").count(), 3);
}

#[test]
fn dedupe_own_ids_other_runs_claims_and_the_same_issue_twice() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let own = vec!["7".to_string()];
    let j1 = q.enqueue(&spec("ready-pickup", "", "a-d1", &["7", "8"])).unwrap();
    let other = q.dir().join("claimed/run-other/20261211T000001Z-0000beef.json");
    mkjob(&other, "20261211T000001Z-0000beef", "ready-pickup", &["9"], "", "a-x");
    fs::write(pid_marker(&other, "9"), format!("{}\n", std::process::id())).unwrap();
    let p = q.take("run-unit", &own, no_held).unwrap();
    let claimed = q.dir().join(format!("claimed/run-unit/{j1}.json"));
    assert_eq!(p, vec![Pending { file: claimed.clone(), id: "8".into() }], "only #8 of the first job is pending");
    assert_eq!(kinds("a-d1", "#7 not queued: already in run run-unit"), "report");
    assert!(done_marker(&claimed, "7").is_file(), "dropped id marked done");
    let j2 = q.enqueue(&spec("ready-pickup", "", "a-d2", &["9", "8"])).unwrap();
    assert_eq!(q.take("run-unit", &own, no_held), Some(vec![]), "everything dropped: nothing to start");
    assert_eq!(kinds("a-d2", "#9 not queued: already in run run-other"), "report");
    assert_eq!(kinds("a-d2", "#8 not queued: already in run run-unit"), "report");
    assert!(!q.dir().join(format!("claimed/run-unit/{j2}.json")).exists(), "emptied job deleted");
    assert!(q.find(&j1).is_some());
}

#[test]
fn a_queued_issue_held_by_an_open_blocker_gets_one_error_and_does_not_run() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let stub = tempfile::tempdir().unwrap();
    let gh = stub.path().join("gh");
    crate::write_exe(
        &gh,
        "#!/bin/sh\ncase \"$*\" in\n  *\"issue view 20 \"*\"--json body\"*) echo '{\"body\":\"Blocked by: #9\"}' ;;\n  *\"issue view 9 \"*\"--json state\"*) echo OPEN ;;\n  *\"issue view\"*\"--json body\"*) echo '{\"body\":\"\"}' ;;\n  *) exit 0 ;;\nesac\n",
    );
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::set_var("PATH", std::env::join_paths(std::iter::once(stub.path().to_path_buf()).chain(std::env::split_paths(&path))).unwrap());
    fn held(_: &Path, ids: &[String]) -> Vec<(String, String)> {
        gh_held("stub/repo", ids)
    }
    let q = queue(repo.path());
    let id = q.enqueue(&spec("ready-pickup", "", "a-fr", &["20", "21"])).unwrap();
    let p = q.take("run-unit", &[], held);
    std::env::set_var("PATH", path);
    let claimed = q.dir().join(format!("claimed/run-unit/{id}.json"));
    assert_eq!(p, Some(vec![Pending { file: claimed, id: "21".into() }]), "held #20 dropped, #21 pending");
    assert_eq!(kinds("a-fr", "#20 held: blocked by open #9"), "error");
}

#[test]
fn the_drain_gate_reads_the_repo_of_the_queue_and_orch_frontier_zero_disables_it() {
    let _home = TempHome::new();
    let stub = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let gh = stub.path().join("gh");
    // The slug is asked from the queue's repo root; an inherited GH_REPO is not read.
    crate::write_exe(&gh, "#!/bin/sh\ncase \"$*\" in\n  *nameWithOwner*) [ -f here ] && echo stub/repo ;;\n  *\"--repo stub/repo --json body\"*) echo '{\"body\":\"Blocked by: #9\"}' ;;\n  *\"--json body\"*) echo '{\"body\":\"\"}' ;;\n  *\"--json state\"*) echo OPEN ;;\n  *) exit 0 ;;\nesac\n");
    std::fs::write(repo.path().join("here"), "").unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::set_var("PATH", std::env::join_paths(std::iter::once(stub.path().to_path_buf()).chain(std::env::split_paths(&path))).unwrap());
    std::env::set_var("GH_REPO", "wrong/repo");
    let ids = vec!["20".to_string()];
    std::env::remove_var("ORCH_FRONTIER");
    let gated = default_held(repo.path(), &ids);
    std::env::set_var("ORCH_FRONTIER", "0");
    let open = default_held(repo.path(), &ids);
    std::env::remove_var("ORCH_FRONTIER");
    std::env::remove_var("GH_REPO");
    std::env::set_var("PATH", path);
    assert_eq!(gated.len(), 1, "the blocker holds #20");
    assert!(open.is_empty(), "ORCH_FRONTIER=0 skips the gate");
}

#[test]
fn ids_are_checked_on_bytes_so_a_hostile_job_file_cannot_panic_the_holder() {
    assert!(valid_job_id("20261211T000000Z-0000abcd"));
    // 25 bytes, with a multi-byte character straddling byte 8.
    assert!(!valid_job_id("2026121\u{e9}T000000Z-0000ab"));
    assert!(!valid_job_id("20261211T000000Z-0000ABCD"));
    assert!(!valid_job_id("20261211T000000Z-0000abc"));
    assert!(valid_issue_id("a-card_slug") && valid_issue_id("730"));
    assert!(!valid_issue_id("-x") && !valid_issue_id("a/b") && !valid_issue_id(&"a".repeat(81)));
}

#[test]
fn blocker_lines_parse_like_the_bash_frontier() {
    assert_eq!(parse_blockers("intro\nBlocked by: #12, owner/other-repo#15 and #12, ADR-004\nBlocked by: #99"), ["12", "owner/other-repo#15"]);
    assert_eq!(parse_blockers("  blocked   BY :#3"), ["3"]);
    assert!(parse_blockers("not blocked by: #1\nblockedby: #2").is_empty());
    assert_eq!(held_phrase("15"), "blocked by open #15");
    assert_eq!(held_phrase("o/r#15"), "blocked by open o/r#15");
    assert_eq!(held_phrase("missing:15"), "blocker #15 not found");
    assert_eq!(held_phrase("body-fetch-failed"), "body fetch failed");
}

#[test]
fn stale_claims_are_requeued_and_a_claim_with_a_live_worker_stays() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let mut dead = Command::new("true").spawn().unwrap();
    dead.wait().unwrap();
    let mut sleeper = Command::new("sleep").arg("30").spawn().unwrap();
    let (dj, lj) = ("20261211T000002Z-0000dead", "20261211T000003Z-00001e1e");
    let df = q.dir().join(format!("claimed/run-dead/{dj}.json"));
    mkjob(&df, dj, "ready-pickup", &["40", "41"], "", "a-st");
    fs::write(pid_marker(&df, "41"), format!("{}\n", dead.id())).unwrap();
    mark_done(&df, "40");
    let lf = q.dir().join(format!("claimed/run-live/{lj}.json"));
    mkjob(&lf, lj, "ready-pickup", &["42"], "", "a-st");
    fs::write(pid_marker(&lf, "42"), format!("{}\n", sleeper.id())).unwrap();

    q.requeue_stale("run-unit");
    let queued = q.dir().join(format!("{dj}.json"));
    assert!(queued.is_file(), "dead run's claim back in the queue");
    assert!(done_marker(&queued, "40").is_file(), "its done marker travels with it");
    assert!(!pid_marker(&df, "41").exists() && !q.dir().join("claimed/run-dead").exists(), "pid file and empty claim dir removed");
    assert!(lf.is_file(), "claim with a live worker pid stays (crash, #550)");
    let p = q.take("run-unit", &[], no_held).unwrap();
    assert_eq!(p.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["41"], "requeued job skips the id already done");

    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
    q.requeue_stale("run-unit");
    assert!(q.dir().join(format!("{lj}.json")).is_file(), "requeued once its worker is gone");
}

#[test]
fn a_two_id_job_ends_once_after_the_last_terminal_line() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let fj = "20261211T000004Z-0000f1f1";
    let f = q.dir().join(format!("claimed/run-unit/{fj}.json"));
    mkjob(&f, fj, "ready-pickup", &["31", "32"], "", "a-fin");
    fs::write(pid_marker(&f, "31"), "1\n").unwrap();
    q.finalize(&f, "31", 0, "run-unit");
    assert!(f.is_file(), "job kept while #32 runs");
    assert_eq!(kinds("a-fin", "finished"), "", "no job-end line yet");
    assert_eq!(kinds("a-fin", "worker #31 done"), "done");
    q.finalize(&f, "32", 3, "run-unit");
    assert_eq!(kinds("a-fin", "worker #32 blocked: exit 3"), "error");
    assert_eq!(kinds("a-fin", &format!("job {fj} finished in run run-unit")), "report", "one job-end report");
    assert!(!f.exists(), "job file deleted after the last id");
    let left: Vec<_> = fs::read_dir(q.dir().join("claimed/run-unit")).unwrap().flatten().collect();
    assert!(left.is_empty(), "markers and pid files gone: {left:?}");
    let actions: Vec<_> = queue_events().iter().map(|e| e["data"]["action"].as_str().unwrap().to_string()).collect();
    assert_eq!(actions, ["drain"]);
}

#[test]
fn a_job_bash_enqueued_is_taken_here_and_a_job_enqueued_here_passes_bash_validation() {
    if !have("bash") || !have("jq") {
        return;
    }
    let home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let lib = lib_dir();
    let bash = |script: &str, args: &[&str]| {
        Command::new("bash")
            .args(["-c", script, "_"])
            .args(args)
            .env("ORCH_REPO", repo.path())
            .env("CDAMUX_HOME", home.path())
            .output()
            .unwrap()
    };
    // bash -> rust
    let out = bash(
        "source \"$1/queue.sh\"; orch_queue_enqueue ready-pickup '' a-bash '{\"ORCH_MAX_ITER\":\"2\"}' 11 12",
        &[lib.to_str().unwrap()],
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(q.list().iter().map(|l| l.job.id.clone()).collect::<Vec<_>>(), std::slice::from_ref(&id));
    let p = q.take("rust-run", &[], no_held).unwrap();
    assert_eq!(p.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["11", "12"]);
    // rust -> bash
    let mine = q.enqueue(&spec("pr-fix", "58", "a-rust", &[])).unwrap();
    let file = q.dir().join(format!("{mine}.json"));
    let ok = bash("source \"$1/queue.sh\"; orch_queue_validate \"$2\"", &[lib.to_str().unwrap(), file.to_str().unwrap()]);
    assert!(ok.status.success(), "bash rejects a job written here: {}", String::from_utf8_lossy(&ok.stderr));
    // An orch.sh holder claims it: the claim lands where a Rust holder looks, with pr-<n> as id.
    let took = bash(
        "L=\"$1\"; for f in worktree loop progress frontier queue; do source \"$L/$f.sh\"; done; \
         ORCH_RUN_ID=bash-run ORCH_FRONTIER=0; orch_queue_take 2>/dev/null; echo \"${ORCH_QUEUE_PENDING[*]}\"",
        &[lib.to_str().unwrap()],
    );
    let line = String::from_utf8_lossy(&took.stdout).trim().to_string();
    assert_eq!(line, format!("{}/claimed/bash-run/{mine}.json|pr-58", q.dir().display()), "{}", String::from_utf8_lossy(&took.stderr));
    let listed = q.list();
    // The first job is still claimed by the Rust holder above, the second by the bash one.
    assert_eq!(listed.iter().map(|l| l.claimed_by.clone()).collect::<Vec<_>>(), [Some("bash-run".to_string()), Some("rust-run".to_string())]);
}

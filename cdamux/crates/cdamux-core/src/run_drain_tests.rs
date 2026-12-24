//! Holder, launcher and waiter: the launcher and drain cases of `tests/test_lock_queue.sh` and
//! `tests/test_lock_retry.sh`, with a fake worker (`sh -c "exit N"`) in place of `cdamux run`.

use super::*;
use crate::fold;
use crate::hermetic::Command;
use crate::paths::TempHome;
use crate::queue::tests::{kinds, mkjob, no_held, queue, queue_events, spec};
use std::fs;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

/// One worker per id: exit 1 for id `9`, else 0.
struct Fake;

impl Spawner for Fake {
    fn spawn(&self, _job: &Job, id: &str) -> io::Result<Child> {
        Command::new("sh").args(["-c", if id == "9" { "exit 1" } else { "exit 0" }]).spawn()
    }
}

fn launch<'a>(repo: &'a Path, run: &'a str, spec: Option<&'a JobSpec>, wait: Duration) -> Launch<'a> {
    static BUSY: AtomicUsize = AtomicUsize::new(0);
    Launch { repo, run, spec, spawner: &Fake, own_ids: vec![], max_parallel: 3, own_busy: &BUSY, unqueueable: None, wait, own_refused: &|_| false }
}

#[test]
fn a_refused_direct_run_queues_its_dropped_duplicate_again() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    q.enqueue(&spec("ready-pickup", "", "a-sh", &["1"])).unwrap();
    let mut l = launch(repo.path(), "run-1", None, Duration::from_millis(50));
    l.own_ids = vec!["1".into()];
    l.own_refused = &|id| id == "1";
    assert!(matches!(run_or_queue(l, || ()), Gate::Ran(())));
    let left = q.list();
    assert_eq!((left.len(), left[0].job.issues.clone()), (1, vec!["1".to_string()]));
}

/// What `run --queue` does when the holder released right after the enqueue.
#[test]
fn the_post_enqueue_drain_reports_a_refused_job() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let job = q.enqueue(&spec("ready-pickup", "", "a-pe", &["8"])).unwrap();
    assert!(drain_queued(repo.path(), "run-q", &Refusing, 3, &job));
    assert_eq!(q.list().len(), 1, "kept");
}

#[test]
fn own_and_queued_workers_share_the_cap() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    q.enqueue(&spec("pr-fix", "78", "a-cap", &[])).unwrap();
    let holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let busy = AtomicUsize::new(1);
    let (ran_while_full, failed) = holder.run_sharing(&busy, &Fake, vec!["1".into()], 1, no_held, || {
        std::thread::sleep(Duration::from_millis(300));
        !kinds("a-cap", "worker #pr-78").is_empty()
    });
    assert!(!ran_while_full, "the own worker takes the only slot");
    assert_eq!((kinds("a-cap", "worker #pr-78 done").as_str(), failed), ("done", 0), "run once the own work ended");
}

#[test]
fn an_unqueueable_job_waits_for_the_lock() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let _holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let s = spec("ready-pickup", "", "a-gp", &["1"]);
    let mut l = launch(repo.path(), "run-2", Some(&s), Duration::from_millis(100));
    l.unqueueable = Some("--graph-plan");
    assert!(matches!(run_or_queue(l, || ()), Gate::Held(_)));
    assert!(q.list().is_empty(), "nothing queued");
}

#[test]
fn a_pass_with_a_failing_worker_is_reported_as_failed() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    q.enqueue(&spec("ready-pickup", "", "a-f", &["9"])).unwrap();
    assert_eq!(drain_once(repo.path(), "run-d", &Fake, 3), Ok(DrainEnd::Failed));
}

/// Id `8` is refused at launch, every other id runs.
struct Refusing;

impl Spawner for Refusing {
    fn spawn(&self, _job: &Job, id: &str) -> io::Result<Child> {
        Command::new("sh").args(["-c", if id == "8" { "exit 78" } else { "exit 0" }]).spawn()
    }
}

#[test]
fn a_refused_launch_keeps_its_id_queued_and_is_not_retried() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let job = q.enqueue(&spec("ready-pickup", "", "a-ref", &["3", "8"])).unwrap();
    assert_eq!(drain_once(repo.path(), "run-d", &Refusing, 3), Ok(DrainEnd::Refused));
    let left = q.list();
    assert_eq!((left.len(), left[0].job.id.clone(), left[0].claimed_by.clone()), (1, job.clone(), None));
    assert!(queue::done_marker(&left[0].path, "3").exists(), "the id that ran is not run again");
    assert!(!queue::done_marker(&left[0].path, "8").exists());
    assert_eq!(kinds("a-ref", "worker #8 not started"), "error");
    let waited = wait_for_job(repo.path(), &job, "run-w", &Refusing, 3, Duration::from_secs(60), Duration::from_millis(20));
    assert_eq!(waited, DrainEnd::Refused, "the waiter does not retry a refusal until its bound");
    assert_eq!(drain_once(repo.path(), "run-e", &Fake, 3), Ok(DrainEnd::Done));
    assert!(q.list().is_empty(), "runs once the launch is accepted");
}

fn fast_poll() {
    std::env::set_var("ORCH_QUEUE_POLL_SECS", "0.02");
}

fn wait_until(secs: u64, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn a_held_lock_exits_75_naming_the_holder_and_starts_no_worker() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let _q = queue(repo.path());
    let holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let ran = AtomicBool::new(false);
    let gate = run_or_queue(launch(repo.path(), "run-2", None, Duration::from_millis(50)), || ran.store(true, Ordering::SeqCst));
    match gate {
        Gate::Held(e @ LockError::Held { .. }) => {
            assert!(e.to_string().starts_with("orch: lock held by run hold-1 ("), "{e}");
            assert_eq!(lock::EXIT_LOCK_HELD, 75);
        }
        _ => panic!("expected Held"),
    }
    assert!(!ran.load(Ordering::SeqCst), "no duplicate worker");
    assert_eq!(drain_once(repo.path(), "run-3", &Fake, 3), Ok(DrainEnd::Held("hold-1".into())));
    drop(holder);
}

#[test]
fn queue_flag_enqueues_for_the_holder_and_reports_to_the_requester() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let _holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let s = spec("pr-fix", "58", "a-l2", &[]);
    let ran = AtomicBool::new(false);
    let gate = run_or_queue(launch(repo.path(), "run-2", Some(&s), Duration::from_millis(50)), || ran.store(true, Ordering::SeqCst));
    let Gate::Queued { held, job } = gate else { panic!("expected Queued") };
    assert_eq!(held, "hold-1");
    assert!(!ran.load(Ordering::SeqCst));
    assert_eq!(q.list().iter().map(|l| l.job.id.clone()).collect::<Vec<_>>(), std::slice::from_ref(&job), "one job file");
    assert_eq!(kinds("a-l2", &format!("orch: queued job {job} for run hold-1")), "report");
}

#[test]
fn a_drain_pass_on_a_free_lock_runs_a_queued_job_and_reports_to_its_requester() {
    // What the post-release check of `run_or_queue` and the waiter both do.
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let s = spec("ready-pickup", "", "a-l3", &["3"]);
    let id = q.enqueue(&s).unwrap();
    assert_eq!(drain_once(repo.path(), "run-d", &Fake, 3), Ok(DrainEnd::Done));
    assert!(q.find(&id).is_none());
    assert_eq!(kinds("a-l3", "worker #3 done"), "done");
    assert_eq!(kinds("a-l3", &format!("job {id} finished in run run-d")), "report");
}

#[test]
fn a_failed_enqueue_waits_for_the_lock_then_runs_once() {
    // #462: the queue directory is a file, so the job cannot be queued.
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    fs::create_dir_all(repo.path().join(".orch")).unwrap();
    fs::write(q.dir(), "").unwrap();
    let holder = Holder::acquire(repo.path(), "hold-1");
    // A file at .orch/queue also stops the holder mark: the lock itself is still taken.
    let holder = holder.unwrap();
    let s = spec("ready-pickup", "", "a-l462", &["1"]);
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(holder);
    });
    let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let r = runs.clone();
    let gate = run_or_queue(launch(repo.path(), "run-2", Some(&s), Duration::from_secs(10)), move || {
        r.fetch_add(1, Ordering::SeqCst);
    });
    release.join().unwrap();
    assert!(matches!(gate, Gate::Ran(())));
    assert_eq!(runs.load(Ordering::SeqCst), 1, "exactly one run after the release");
    assert_eq!(kinds("a-l462", "lock held by run hold-1"), "report", "the held run is reported while waiting");
}

#[test]
fn a_wait_that_ends_held_reports_and_stops_without_a_third_try() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    fs::create_dir_all(repo.path().join(".orch")).unwrap();
    fs::write(q.dir(), "").unwrap();
    let _holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let s = spec("ready-pickup", "", "a-l462", &["1"]);
    let gate = run_or_queue(launch(repo.path(), "run-2", Some(&s), Duration::from_millis(300)), || ());
    assert!(matches!(gate, Gate::Held(LockError::Held { .. })));
    assert_eq!(kinds("a-l462", "lock held by run hold-1"), "report,report", "both 75s are reported");
}

#[test]
fn the_holder_drains_jobs_while_its_own_work_runs_and_lines_go_to_the_requester() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let own = q.enqueue(&spec("ready-pickup", "", "a-dup", &["1"])).unwrap();
    let a = q.enqueue(&spec("ready-pickup", "", "a-req", &["2", "9"])).unwrap();
    let b = q.enqueue(&spec("pr-fix", "78", "a-req", &[])).unwrap();
    let holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let mut during = false;
    holder.run(&Fake, vec!["1".into()], 3, no_held, || {
        // The holder's own work is still going while the queued jobs finish.
        during = wait_until(20, || kinds("a-req", &format!("job {a} finished")) == "report" && kinds("a-req", &format!("job {b} finished")) == "report");
    });
    assert!(during, "queued jobs finished while the holder's own work ran");
    assert_eq!(kinds("a-dup", "#1 not queued: already in run hold-1"), "report", "duplicate issue: one report, no worker");
    assert_eq!(kinds("a-req", "worker #2 done"), "done");
    assert_eq!(kinds("a-req", "worker #9 blocked"), "error", "the failing job's error goes to its requester");
    assert_eq!(kinds("a-req", "worker #pr-78 done"), "done");
    assert!(q.list().is_empty(), "no job file left");
    let _ = own;
    let actions: Vec<_> = queue_events().iter().map(|e| e["data"]["action"].as_str().unwrap().to_string()).collect();
    assert_eq!(actions.iter().filter(|a| *a == "claim").count(), 3);
    assert_eq!(actions.iter().filter(|a| *a == "drain").count(), 2);
    assert_eq!(actions.iter().filter(|a| *a == "drop").count(), 1, "the duplicate job was dropped");
    assert!(!q.holder_alive(), "holder mark removed with the lock");
}

/// Like [`Fake`], but it can only run `pr-fix` (what `cdamux run` runs until slice 5b of #679).
struct PrFixOnly;

impl Spawner for PrFixOnly {
    fn spawn(&self, job: &Job, id: &str) -> io::Result<Child> {
        Fake.spawn(job, id)
    }

    fn modes(&self) -> &'static [&'static str] {
        &["pr-fix"]
    }
}

#[test]
fn a_job_this_holder_cannot_run_stays_queued_for_an_orch_sh_holder() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let issue = q.enqueue(&spec("ready-pickup", "", "a-i", &["5"])).unwrap();
    let pr = q.enqueue(&spec("pr-fix", "58", "a-i", &[])).unwrap();
    assert_eq!(drain_once(repo.path(), "run-d", &PrFixOnly, 3), Ok(DrainEnd::Done));
    assert!(q.find(&pr).is_none(), "the pr-fix job ran");
    let left = q.find(&issue).expect("the issue job was not claimed");
    assert_eq!(left, q.dir().join(format!("{issue}.json")), "still queued, not claimed");
    assert_eq!(kinds("a-i", "worker #5"), "", "no line for a job nobody ran");
}

#[test]
fn a_drain_requeues_a_dead_runs_claim_and_runs_it() {
    let _home = TempHome::new();
    fast_poll();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let mut dead = Command::new("true").spawn().unwrap();
    dead.wait().unwrap();
    let kj = "20261211T000005Z-0000c1a1";
    let f = q.dir().join(format!("claimed/dead-run/{kj}.json"));
    mkjob(&f, kj, "ready-pickup", &["4"], "", "a-dr");
    fs::write(crate::queue::pid_marker(&f, "4"), format!("{}\n", dead.id())).unwrap();
    let left = q.enqueue(&spec("ready-pickup", "", "a-dr", &["3"])).unwrap();
    assert_eq!(drain_once(repo.path(), "drain-1", &Fake, 3), Ok(DrainEnd::Done));
    assert_eq!(kinds("a-dr", "worker #3 done"), "done");
    assert_eq!(kinds("a-dr", "worker #4 done"), "done");
    assert_eq!(kinds("a-dr", "finished in run drain-1"), "report,report");
    assert!(q.find(kj).is_none() && q.find(&left).is_none());
}

#[test]
fn the_waiter_tells_the_requester_once_when_no_live_holder_remains_past_the_bound() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    // A lock held by a process that is not a cdamux holder: no holder.pid.
    let lock_file = repo.path().join(".orch/orch.lock");
    let _foreign = lock::acquire_run_at(&lock_file, "stuck-run", LockMode::detect()).unwrap();
    let id = q.enqueue(&spec("ready-pickup", "", "a-l3", &["3"])).unwrap();
    let end = wait_for_job(repo.path(), &id, "waiter", &Fake, 3, Duration::from_millis(200), Duration::from_millis(20));
    assert_eq!(end, DrainEnd::Expired);
    assert_eq!(kinds("a-l3", "still queued"), "error");
    assert_eq!(kinds("a-l3", "lock held by run stuck-run"), "error", "the error names the holding run");
    assert!(q.find(&id).is_some(), "job stays queued for the next run");
}

#[test]
fn the_waiter_does_not_expire_behind_a_live_holder() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let _foreign = lock::acquire_run_at(&repo.path().join(".orch/orch.lock"), "live-run", LockMode::detect()).unwrap();
    q.holder_mark(std::process::id());
    let id = q.enqueue(&spec("ready-pickup", "", "a-l4", &["4"])).unwrap();
    let path = repo.path().to_path_buf();
    let job = id.clone();
    let waiter = std::thread::spawn(move || wait_for_job(&path, &job, "waiter", &Fake, 3, Duration::from_millis(100), Duration::from_millis(20)));
    // The holder finishes the job after several bounds have gone by.
    std::thread::sleep(Duration::from_millis(600));
    fs::remove_file(q.find(&id).unwrap()).unwrap();
    assert_eq!(waiter.join().unwrap(), DrainEnd::Done);
    assert_eq!(kinds("a-l4", "still queued"), "", "queued behind a live holder: no error");
}

#[test]
fn under_run_only_passes_for_the_run_that_holds_the_lock() {
    let _home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let _q = queue(repo.path());
    assert!(!under_run_ok(repo.path(), "hold-1"), "no holder");
    let _h = Holder::acquire(repo.path(), "hold-1").unwrap();
    assert!(under_run_ok(repo.path(), "hold-1"));
    assert!(!under_run_ok(repo.path(), "other"), "a stray flag never bypasses the lock");
}

#[test]
fn the_locks_projection_shows_the_same_holder_and_queue_as_the_files_after_its_cache_is_deleted() {
    let home = TempHome::new();
    let repo = tempfile::tempdir().unwrap();
    let q = queue(repo.path());
    let holder = Holder::acquire(repo.path(), "hold-1").unwrap();
    let a = q.enqueue(&spec("ready-pickup", "", "a-p1", &["5", "6"])).unwrap();
    let b = q.enqueue(&spec("pr-fix", "58", "a-p2", &[])).unwrap();
    let c = q.enqueue(&spec("ready-pickup", "", "a-p3", &["7"])).unwrap();
    // Claim by hand, as a drain does (ids of one second sort by their random suffix), and let the
    // broken one go to bad/.
    fs::write(q.dir().join(format!("{c}.json")), "{not json").unwrap();
    assert!(q.take("hold-1", &[], no_held).is_some());
    assert!(q.take("hold-1", &[], no_held).is_some());
    assert_eq!(q.take("hold-1", &[], no_held), None);

    let repo_key = repo.path().display().to_string();
    let snap = fold::refresh(home.path(), true);
    let l = &snap.locks[&repo_key];
    assert_eq!(l.holders["run"].run, "hold-1");
    let files = crate::queue::files_view(&q);
    assert_eq!(l.queue.len(), files.len());
    for (id, f) in &files {
        let j = &l.queue[id];
        assert_eq!((j.status.as_str(), j.mode.as_str(), j.requester.as_str()), (f["status"].as_str().unwrap(), f["mode"].as_str().unwrap(), f["requester"].as_str().unwrap()), "{id}");
        assert_eq!(j.run.as_deref(), f["run"].as_str(), "{id}");
    }
    assert!(l.queue.contains_key(&a) && l.queue.contains_key(&b) && !l.queue.contains_key(&c));

    // Delete the cache: the same projection comes back from the log alone.
    fs::remove_dir_all(home.path().join("proj")).unwrap();
    assert_eq!(fold::refresh(home.path(), true).locks, snap.locks);
    let lines = fold::locks_lines(&snap.locks);
    assert!(lines[1].contains("run lock  run hold-1"), "{lines:?}");

    drop(holder);
    let after = fold::refresh(home.path(), true);
    assert!(after.locks[&repo_key].holders.is_empty(), "released: no holder");
}

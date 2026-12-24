//! `cdamux run` holder side of the job queue (ADR-032 decision 3): take the run lock, drain
//! queued jobs into a pool while the run's own work goes on, and the launcher side that queues
//! a job when the lock is held (`--queue`).
//! No detached waiter: `cdamux run drain --job <id>` is the bounded waiter, called by the
//! scheduler.

use crate::lock::{self, Lock, LockError, LockMode};
use crate::queue::{self, HeldFn, Job, JobSpec, Pending, Queue};
use crate::run_loop::RC_REFUSED;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Bound of the drain waiter (`ORCH_QUEUE_WAIT_SECS`).
pub const WAIT_SECS: u64 = 14_400;

fn env_secs(key: &str, default: f64) -> Duration {
    let v = std::env::var(key).ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v > 0.0 && *v < 1e9);
    Duration::from_secs_f64(v.unwrap_or(default))
}

/// Pool poll interval (`ORCH_QUEUE_POLL_SECS`, 1 s).
pub fn poll_interval() -> Duration {
    env_secs("ORCH_QUEUE_POLL_SECS", 1.0)
}

/// Starts the worker of one queued id.
pub trait Spawner: Sync {
    fn spawn(&self, job: &Job, id: &str) -> io::Result<Child>;

    /// Job modes this spawner can run; the others stay queued.
    fn modes(&self) -> &'static [&'static str] {
        &["ready-pickup", "pr-fix"]
    }
}

/// The real spawner: a child `cdamux run` for the id, told it runs under the holder's lock.
pub struct ExeSpawner {
    pub exe: PathBuf,
    pub repo: PathBuf,
    pub run: String,
}

impl Spawner for ExeSpawner {
    fn spawn(&self, job: &Job, id: &str) -> io::Result<Child> {
        let mut c = Command::new(&self.exe);
        c.arg("run").arg("--repo").arg(&self.repo).args(["--under-run", &self.run]);
        if job.mode == "pr-fix" {
            c.args(["--mode", "pr-fix", "--pr", &job.pr]);
            // The requester's agent, over any `ORCH_AGENT_PR_FIX` of the holder.
            if let Some(agent) = job.env.get("ORCH_AGENT") {
                c.args(["--agent", agent]);
            }
        } else {
            c.args(["--issue", id]);
        }
        // Run-scoped variables are not inherited; the job's allowlisted env is.
        for k in queue::RUN_VARS {
            c.env_remove(k);
        }
        c.envs(&job.env);
        c.stdin(Stdio::null()).spawn()
    }

    // `cdamux run --issue` ships the PR itself since #757 (verifier, review, CI, meta merge), so
    // an issue job runs here like a pr-fix one.
    fn modes(&self) -> &'static [&'static str] {
        &["ready-pickup", "pr-fix"]
    }
}

pub struct DrainOpts<'a> {
    pub run: String,
    /// Ids of the holder's own work (dedupe: a queued job never duplicates them).
    pub own_ids: Vec<String>,
    pub max_parallel: usize,
    /// Slots of `max_parallel` the holder's own workers use: the two pools never add up.
    pub own_busy: &'a AtomicUsize,
    pub poll: Duration,
    pub spawner: &'a dyn Spawner,
    pub held: HeldFn,
}

/// Claim jobs and keep up to `max_parallel` workers running. Returns once `own_done` is set,
/// the pool is empty and nothing is queued. A job enqueued mid-run starts as soon as a slot is
/// free (no blocking wait). Returns how many queued workers failed.
pub fn drain(q: &Queue, o: &DrainOpts, own_done: &AtomicBool) -> usize {
    let mut pool: Vec<(Child, Pending)> = vec![];
    let mut pending: VecDeque<Pending> = VecDeque::new();
    let mut failed = 0;
    let finalize = |p: &Pending, rc: i32, failed: &mut usize| {
        *failed += usize::from(rc != 0);
        q.finalize(&p.file, &p.id, rc, &o.run);
    };
    // Files of claimed jobs with a refused launch, requeued once none of their ids is left.
    let mut kept: Vec<PathBuf> = vec![];
    loop {
        pool.retain_mut(|(child, p)| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(st)) if st.code() == Some(i32::from(RC_REFUSED)) => {
                q.refuse(&p.file, &p.id);
                kept.push(p.file.clone());
                false
            }
            Ok(Some(st)) => {
                finalize(p, st.code().unwrap_or(1), &mut failed);
                false
            }
            Err(_) => {
                finalize(p, 1, &mut failed);
                false
            }
        });
        let done = own_done.load(Ordering::SeqCst);
        let own = if done { 0 } else { o.own_busy.load(Ordering::SeqCst) };
        let cap = o.max_parallel.max(1).saturating_sub(own);
        while pool.len() < cap {
            let Some(p) = pending.pop_front() else {
                match q.take(&o.run, &o.own_ids, o.held) {
                    Some(v) => pending.extend(v),
                    None => break,
                }
                continue;
            };
            let Some(job) = std::fs::read_to_string(&p.file).ok().and_then(|t| serde_json::from_str(&t).ok()).and_then(|v| Job::parse(&v).ok()) else {
                finalize(&p, 1, &mut failed);
                continue;
            };
            match o.spawner.spawn(&job, &p.id) {
                Ok(child) => {
                    let _ = std::fs::write(queue::pid_marker(&p.file, &p.id), format!("{}\n", child.id()));
                    let who = if job.requester.is_empty() { "none" } else { &job.requester };
                    eprintln!("orch: queue: started #{} (job {}, requester {who})", p.id, job.id);
                    pool.push((child, p));
                }
                Err(e) => {
                    eprintln!("orch: queue: cannot start #{}: {e}", p.id);
                    q.refuse(&p.file, &p.id);
                    kept.push(p.file.clone());
                }
            }
        }
        kept.retain(|f| {
            let busy = pool.iter().any(|(_, p)| &p.file == f) || pending.iter().any(|p| &p.file == f);
            if !busy {
                q.requeue(f, &o.run);
            }
            busy
        });
        // `done` as read before the claim above: the last pass claimed with every slot free.
        if pool.is_empty() && pending.is_empty() && done {
            return failed;
        }
        std::thread::sleep(o.poll);
    }
}

/// Sets the flag when dropped.
struct OnDrop<'a>(&'a AtomicBool);

impl Drop for OnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The run lock, the holder mark and the right to drain, held until [`Holder::run`] ends.
pub struct Holder {
    lock: Lock,
    pub queue: Queue,
    pub repo: PathBuf,
    pub run: String,
}

impl Holder {
    /// Take the run lock for `run`; a held lock is [`LockError::Held`] (exit 75). Under the
    /// lock: mark this pid as holder and requeue the claims of dead runs.
    pub fn acquire(repo: &Path, run: &str) -> Result<Self, LockError> {
        let lock = lock::acquire_run(repo, run)?;
        let queue = Queue::new(repo);
        queue.holder_mark(std::process::id());
        queue.requeue_stale(run);
        Ok(Self { lock, queue, repo: repo.to_path_buf(), run: run.to_string() })
    }

    /// Run `work` (the holder's own job) while queued jobs drain into the pool, drain what is
    /// left, then release the lock. A job still queued afterwards waits for `cdamux run drain`.
    pub fn run<T>(self, spawner: &dyn Spawner, own_ids: Vec<String>, max_parallel: usize, held: HeldFn, work: impl FnOnce() -> T) -> T {
        self.run_sharing(&AtomicUsize::new(0), spawner, own_ids, max_parallel, held, work).0
    }

    /// [`Holder::run`] where `work` keeps `own_busy` at the slots it uses; also returns how
    /// many queued workers failed.
    pub fn run_sharing<T>(
        self,
        own_busy: &AtomicUsize,
        spawner: &dyn Spawner,
        own_ids: Vec<String>,
        max_parallel: usize,
        held: HeldFn,
        work: impl FnOnce() -> T,
    ) -> (T, usize) {
        let (mut work, mut out) = (Some(work), None);
        let failed = self.pass(own_busy, spawner, own_ids, max_parallel, held, &mut || out = work.take().map(|w| w()));
        (out.expect("the holder's work ran once"), failed)
    }

    // Not generic: the final pass below calls it again.
    fn pass(mut self, own_busy: &AtomicUsize, spawner: &dyn Spawner, own_ids: Vec<String>, max_parallel: usize, held: HeldFn, work: &mut dyn FnMut()) -> usize {
        self.queue.set_modes(spawner.modes());
        let opts = DrainOpts { run: self.run.clone(), own_ids, max_parallel, own_busy, poll: poll_interval(), spawner, held };
        let own_done = AtomicBool::new(false);
        let mut failed = 0;
        std::thread::scope(|s| {
            // A drain that panics must not lose the holder's own result.
            s.spawn(|| {
                failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drain(&self.queue, &opts, &own_done))).unwrap_or(1);
            });
            // Set on unwind too: the scope joins the drain, which only ends once it is set.
            let _done = OnDrop(&own_done);
            work();
        });
        self.queue.holder_clear(std::process::id());
        self.lock.release();
        // A job enqueued after the last pass but before the release would be stranded (no
        // waiter daemon): take the lock again for one more pass; it ends once nothing runnable is left.
        let left = self.queue.pending_after(&self.run);
        if left > 0 {
            match Holder::acquire(&self.repo, &self.run) {
                Ok(mut h) => {
                    h.queue.set_refused(self.queue.refused());
                    failed += h.pass(&AtomicUsize::new(0), spawner, vec![], max_parallel, held, &mut || ());
                }
                Err(_) => eprintln!("orch: queue: {left} job(s) left in {}; `cdamux run drain` runs them", self.queue.dir().display()),
            }
        }
        failed
    }
}

/// Where the holder's run id sits next to the lock (flock or mkdir mode); `unknown` when absent.
pub fn lock_run_id(repo: &Path) -> String {
    let lock = repo.join(".orch/orch.lock");
    let read = |p: PathBuf| std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let mut flock_run = lock.as_os_str().to_owned();
    flock_run.push(".run");
    let mut mkdir_run = lock.as_os_str().to_owned();
    mkdir_run.push(".d/run");
    let want_mkdir = LockMode::detect() == LockMode::Mkdir;
    let (a, b) = (PathBuf::from(flock_run), PathBuf::from(mkdir_run));
    let paths = if want_mkdir { [b, a] } else { [a, b] };
    paths.into_iter().find_map(read).unwrap_or_else(|| "unknown".into())
}

/// `--under-run`: a worker spawned by the holder of `run` may skip the lock. Refused unless
/// that run really holds it, so a stray flag never bypasses the lock.
pub fn under_run_ok(repo: &Path, run: &str) -> bool {
    lock_run_id(repo) == run && Queue::new(repo).holder_alive()
}

pub enum Gate<T> {
    /// This process took the lock and ran the work.
    Ran(T),
    /// The lock is held: the job was queued for `held`; no worker was started here.
    Queued { held: String, job: String },
    /// The holder released at once, and the launch of the queued job was refused here: it
    /// stays queued.
    Refused { job: String },
    /// The lock is held and the job was not queued (or the wait ended): exit 75.
    Held(LockError),
}

/// What [`run_or_queue`] needs to take the lock, or to queue the job.
pub struct Launch<'a> {
    pub repo: &'a Path,
    pub run: &'a str,
    /// The job to queue on a held lock (`--queue`); `None`: a held lock is exit 75.
    pub spec: Option<&'a JobSpec>,
    pub spawner: &'a dyn Spawner,
    pub own_ids: Vec<String>,
    pub max_parallel: usize,
    /// Slots `work` uses, kept by it; starts at its own ids, up to `max_parallel`.
    pub own_busy: &'a AtomicUsize,
    /// Why the job cannot be queued (`--graph-plan`): wait for the lock instead.
    pub unqueueable: Option<&'a str>,
    /// Bound of the wait that follows a failed enqueue.
    pub wait: Duration,
    /// Asked after `work`, per own id: was its launch refused?
    pub own_refused: &'a dyn Fn(&str) -> bool,
}

/// Run the holder's own `work`; a queued duplicate dropped for an id whose launch was then
/// refused is queued again, so it is not lost.
fn run_own<T>(h: Holder, own_busy: &AtomicUsize, spawner: &dyn Spawner, own_ids: Vec<String>, max_parallel: usize, own_refused: &dyn Fn(&str) -> bool, work: impl FnOnce() -> T) -> T {
    let (shadowed, q) = (h.queue.shadowed(), Queue::new(&h.repo));
    let out = h.run_sharing(own_busy, spawner, own_ids, max_parallel, queue::default_held, work).0;
    let dropped = shadowed.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
    for (id, spec) in dropped.into_iter().filter(|(id, _)| own_refused(id)) {
        match q.enqueue(&spec) {
            Ok(job) => {
                eprintln!("orch: queue: #{id} refused here; queued again as job {job}");
                q.say(&spec.requester, "error", &format!("#{id} not started: launch refused; queued again as job {job}"));
            }
            Err(e) => {
                eprintln!("orch: queue: #{id} refused here and cannot be queued again: {e}");
                q.say(&spec.requester, "error", &format!("#{id} not started: launch refused and not queued: {e}"));
            }
        }
    }
    out
}

/// The post-enqueue drain of `--queue`, for a holder that released in between. True when the
/// launch of `job` was refused.
fn drain_queued(repo: &Path, run: &str, spawner: &dyn Spawner, max_parallel: usize, job: &str) -> bool {
    let Ok(h) = Holder::acquire(repo, run) else { return false };
    let refused = h.queue.refused();
    h.run(spawner, vec![], max_parallel, queue::default_held, || ());
    refused.lock().is_ok_and(|r| r.contains(job))
}

/// Take the lock and run `work`, or on a held lock (`spec` set, `--queue`) queue the job for
/// the holder. A failed enqueue falls back to waiting for the lock (#462) up to `wait`,
/// then one attempt; never a third. Reports go to the requester of the job.
pub fn run_or_queue<T>(l: Launch, work: impl FnOnce() -> T) -> Gate<T> {
    let Launch { repo, run, spec, spawner, own_ids, max_parallel, own_busy, unqueueable, wait, own_refused } = l;
    let q = Queue::new(repo);
    own_busy.store(own_ids.len().min(max_parallel.max(1)), Ordering::SeqCst);
    let held = match Holder::acquire(repo, run) {
        Ok(h) => return Gate::Ran(run_own(h, own_busy, spawner, own_ids, max_parallel, own_refused, work)),
        Err(e @ LockError::Held { .. }) => e,
        Err(e) => return Gate::Held(e),
    };
    // The held-lock notice, with the holder's run id.
    eprintln!("{held}");
    let (Some(spec), LockError::Held { run_id, .. }) = (spec, &held) else { return Gate::Held(held) };
    match unqueueable.map_or_else(|| q.enqueue(spec), |why| Err(why.to_string())) {
        Ok(job) => {
            q.say(&spec.requester, "report", &format!("orch: queued job {job} for run {run_id}"));
            // The holder may have released between our refusal and the enqueue and never see
            // this job: take the lock and drain it ourselves (the post-release check).
            if drain_queued(repo, run, spawner, max_parallel, &job) {
                return Gate::Refused { job };
            }
            Gate::Queued { held: run_id.clone(), job }
        }
        Err(why) => {
            eprintln!("queue: job not queueable ({why}); waiting for the lock (#462)");
            q.say(&spec.requester, "report", &held.to_string());
            let start = Instant::now();
            loop {
                match Holder::acquire(repo, run) {
                    Ok(h) => return Gate::Ran(run_own(h, own_busy, spawner, own_ids, max_parallel, own_refused, work)),
                    Err(e @ LockError::Held { .. }) if start.elapsed() >= wait => {
                        q.say(&spec.requester, "report", &e.to_string());
                        return Gate::Held(e);
                    }
                    Err(LockError::Held { .. }) => std::thread::sleep(Duration::from_millis(200)),
                    Err(e) => return Gate::Held(e),
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum DrainEnd {
    /// The queue was drained (`--job`: the job is gone).
    Done,
    /// One pass drained the queue and a worker failed.
    Failed,
    /// A launch was refused (`--job`: of that job): the job stays queued.
    Refused,
    /// Another run holds the lock (one pass, no `--job`): exit 75.
    Held(String),
    /// `--job`: still queued after the bound, with no live holder or worker.
    Expired,
}

/// `cdamux run drain`: one pass as the holder. A held lock is [`DrainEnd::Held`].
pub fn drain_once(repo: &Path, run: &str, spawner: &dyn Spawner, max_parallel: usize) -> Result<DrainEnd, LockError> {
    match Holder::acquire(repo, run) {
        Ok(h) => {
            let refused = h.queue.refused();
            let (_, failed) = h.run_sharing(&AtomicUsize::new(0), spawner, vec![], max_parallel, queue::default_held, || ());
            if refused.lock().is_ok_and(|r| !r.is_empty()) {
                return Ok(DrainEnd::Refused);
            }
            Ok(if failed == 0 { DrainEnd::Done } else { DrainEnd::Failed })
        }
        Err(LockError::Held { run_id, .. }) => Ok(DrainEnd::Held(run_id)),
        Err(e) => Err(e),
    }
}

/// `cdamux run drain --job <id>`: the waiter. Loops while the job exists (queued or claimed).
/// A live worker on the job or a live holder (`holder.pid`) will finish it: wait. Else a free
/// lock: drain once. Never gives up on a held lock alone: a SIGKILLed run's pool children keep
/// the flock until they exit. `wait` counts only time with no live holder and no live worker;
/// on expiry the requester gets one `error` and the job stays queued for the next run.
pub fn wait_for_job(repo: &Path, job: &str, run: &str, spawner: &dyn Spawner, max_parallel: usize, wait: Duration, poll: Duration) -> DrainEnd {
    let q = Queue::new(repo);
    let mut start = Instant::now();
    while let Some(f) = q.find(job) {
        // `f` may have been claimed since the find: re-resolve before judging liveness.
        let live = Queue::job_live(&f) || q.holder_alive() || q.find(job).is_some_and(|f2| Queue::job_live(&f2));
        if live {
            start = Instant::now();
            std::thread::sleep(poll);
            continue;
        }
        if q.find(job).is_none() {
            break;
        }
        if let Ok(h) = Holder::acquire(repo, run) {
            let refused = h.queue.refused();
            h.run(spawner, vec![], max_parallel, queue::default_held, || ());
            if refused.lock().is_ok_and(|r| r.contains(job)) {
                return DrainEnd::Refused;
            }
            if q.find(job).is_none() {
                break;
            }
        }
        if start.elapsed() >= wait {
            let req = std::fs::read_to_string(&f)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .and_then(|v| Job::parse(&v).ok())
                .map(|j| j.requester)
                .unwrap_or_default();
            let secs = wait.as_secs();
            eprintln!("queue: job {job} still queued after {secs}s");
            q.say(
                &req,
                "error",
                &format!("orch: job {job} still queued after {secs}s: lock held by run {} with no live holder (job kept in .orch/queue)", lock_run_id(repo)),
            );
            return DrainEnd::Expired;
        }
        std::thread::sleep(poll);
    }
    DrainEnd::Done
}

#[cfg(test)]
#[path = "run_drain_tests.rs"]
mod tests;

/// Bound and poll of the waiter from the environment (`ORCH_QUEUE_WAIT_SECS`, `ORCH_QUEUE_WAIT_POLL`).
pub fn wait_from_env() -> (Duration, Duration) {
    (env_secs("ORCH_QUEUE_WAIT_SECS", WAIT_SECS as f64), env_secs("ORCH_QUEUE_WAIT_POLL", 2.0))
}

//! Job queue for the run that holds the repo lock (ADR-032 decision 3; ADR-020 decision 4,
//! amended 2026-12-11). Same files as the
//! former bash harness; `cdamux run` holders drain each other's jobs. Layout under `<repo>/.orch/queue/`:
//!
//! - `<job>.json`: queued job (written as `.tmp.<id>`, then renamed)
//! - `claimed/<run_id>/<job>.json`: owned by run `<run_id>` (rename = one owner)
//! - `claimed/<run_id>/<job>.json.<wid>.pid` / `.<wid>.done`: worker pid, worker ended
//! - `bad/<job>.json`: rejected by [`Job::parse`]
//! - `holder.pid`: pid of the run that holds the lock
//! - `log/<job>.log`: reserved for the waiter's output
//!
//! A job is data, never evaluated: env keys pass [`ENV_KEYS`], ids a pattern. Every change is
//! a `queue{action: enqueue|claim|drop|drain, job}` event (fail-open); the files are the cache
//! and `fold::Snapshot::locks` the projection.

use crate::log::{self, NewEvent};
use crate::lock::pid_alive;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Env a job may carry. Lock, run id and repo variables are never copied.
pub const ENV_KEYS: &[&str] = &[
    "ORCH_AGENT", "ORCH_MAX_ITER", "ORCH_FORCE_CLEAN", "ORCH_SILENT_GRAPH_SECS", "ORCH_HEARTBEAT_SECS",
    "ORCH_CI_TIMEOUT", "ORCH_TIER", "ORCH_TIER_MAX",
];
/// Run-scoped variables a drain run must not inherit from the run that started it.
pub const RUN_VARS: &[&str] = &[
    "ORCH_RUN_ID", "ORCH_JOB_REQUESTER", "ORCH_PROGRESS_IDS", "ORCH_PROGRESS_PID", "ORCH_WORKER_ID", "ORCH_WT",
    "ORCH_WORKER_BRANCH", "ORCH_PUSH_BRANCH", "ORCH_VERIFY_TRUST", "ORCH_HEARTBEAT_PID", "ORCH_HEARTBEAT_IDS",
    "ORCH_HEARTBEAT_STARTED", "ORCH_RUN_LIVE", "ORCH_RUN_FINISHED", "ORCH_BASE", "ORCH_DEFAULT_BRANCH", "ORCH_ROLE",
];

/// Sends one line to an agent: `(to, kind, text)`. Fail-open; tests swap it for a recorder.
pub type SendFn = fn(&str, &str, &str);

/// The real sender: `cdamux msg send --to <req> --from <req>` (the requester is its own sender,
/// as in `orch_cdamux_msg_send`).
pub fn send_msg(to: &str, kind: &str, text: &str) {
    if to.is_empty() || text.is_empty() {
        return;
    }
    let _ = crate::msg::msg_send(to, to, kind, text, None, None);
}

// Unit tests record the lines instead of sending them (no agent, no tmux).
#[cfg(not(test))]
const DEFAULT_SEND: SendFn = send_msg;
#[cfg(test)]
const DEFAULT_SEND: SendFn = tests::record;

/// Ids of the jobs a launch was refused for ([`Queue::refuse`]).
pub type Refused = std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>;

/// Queued work dropped because the holder runs that id itself, one spec per `(id, spec)`;
/// queued again when the holder's own launch is refused.
pub type Shadowed = std::sync::Arc<std::sync::Mutex<Vec<(String, JobSpec)>>>;

/// One queued job, as stored in `<job>.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub mode: String,
    pub issues: Vec<String>,
    pub pr: String,
    pub requester: String,
    pub env: BTreeMap<String, String>,
}

fn all_of(s: &str, ok: impl Fn(u8) -> bool) -> bool {
    s.bytes().all(ok)
}

/// `20261211T000000Z-0000abcd`.
pub fn valid_job_id(id: &str) -> bool {
    // Bytes, not `&id[..8]`: a job file is untrusted and may hold multi-byte characters.
    let b = id.as_bytes();
    let digits = |s: &[u8]| s.iter().all(u8::is_ascii_digit);
    b.len() == 25
        && digits(&b[..8])
        && b[8] == b'T'
        && digits(&b[9..15])
        && b[15] == b'Z'
        && b[16] == b'-'
        && b[17..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

fn valid_requester(r: &str) -> bool {
    r.len() <= 64 && all_of(r, |c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// An issue number or a foam card slug.
pub fn valid_issue_id(i: &str) -> bool {
    let b = i.as_bytes();
    (1..=80).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && all_of(i, |c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

impl Job {
    /// `orch_queue_validate`: known mode, numeric PR, ids matching the issue or foam-slug
    /// pattern, a requester id, string env values under allowlisted keys.
    pub fn parse(v: &Value) -> Result<Self, String> {
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        let id = s("id").filter(|i| valid_job_id(i)).ok_or("bad job id")?;
        let requester = s("requester").filter(|r| valid_requester(r)).ok_or("bad requester")?;
        let env_obj = v.get("env").and_then(Value::as_object).ok_or("env is not an object")?;
        let mut env = BTreeMap::new();
        for (k, val) in env_obj {
            let val = val.as_str().ok_or("env value is not a string")?;
            if !ENV_KEYS.contains(&k.as_str()) {
                return Err(format!("env key {k} not allowed"));
            }
            env.insert(k.clone(), val.to_string());
        }
        let issues: Vec<String> = v
            .get("issues")
            .and_then(Value::as_array)
            .ok_or("issues is not an array")?
            .iter()
            .map(|i| i.as_str().filter(|i| valid_issue_id(i)).map(str::to_string).ok_or("bad issue id"))
            .collect::<Result<_, _>>()?;
        let pr = s("pr").ok_or("pr is not a string")?;
        let mode = s("mode").unwrap_or("");
        let ok = match mode {
            "ready-pickup" => !issues.is_empty() && pr.is_empty(),
            "pr-fix" => issues.is_empty() && (1..=9).contains(&pr.len()) && all_of(pr, |c| c.is_ascii_digit()),
            _ => false,
        };
        if !ok {
            return Err(format!("bad mode/issues/pr combination ({mode})"));
        }
        Ok(Self { id: id.into(), mode: mode.into(), issues, pr: pr.into(), requester: requester.into(), env })
    }

    /// Worker ids of the job: its issues, or `pr-<n>`.
    pub fn ids(&self) -> Vec<String> {
        if self.mode == "pr-fix" { vec![format!("pr-{}", self.pr)] } else { self.issues.clone() }
    }

    fn to_value(&self, created: &str) -> Value {
        json!({
            "id": self.id, "created": created, "mode": self.mode, "issues": self.issues,
            "pr": self.pr, "requester": self.requester, "env": self.env,
        })
    }

    fn summary(&self) -> Value {
        json!({"id": self.id, "mode": self.mode, "issues": self.issues, "pr": self.pr, "requester": self.requester})
    }
}

/// What a requester asks for; the queue adds the id.
#[derive(Debug, Clone, Default)]
pub struct JobSpec {
    pub mode: String,
    pub pr: String,
    pub requester: String,
    pub env: BTreeMap<String, String>,
    pub issues: Vec<String>,
}

/// `20261211T000000Z` (UTC, the shape of run ids and job id prefixes).
pub fn utc_stamp() -> String {
    crate::state_finalize::utc_now_iso().replace(['-', ':'], "")
}

fn hex8() -> String {
    use std::io::Read;
    let mut b = [0u8; 4];
    if fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        b = (n ^ std::process::id()).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn new_job_id() -> String {
    format!("{}-{}", utc_stamp(), hex8())
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn pid_file_alive(p: &Path) -> bool {
    read_trim(p).and_then(|s| s.parse::<i32>().ok()).is_some_and(|pid| pid > 0 && pid_alive(pid))
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A job file waiting in the queue, or claimed by a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub job: Job,
    pub path: PathBuf,
    /// `None` while queued, the owning run once claimed.
    pub claimed_by: Option<String>,
}

/// One worker id of a claimed job, ready to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub file: PathBuf,
    pub id: String,
}

/// Open blockers of numeric issues: `(id, reason token)` pairs (see [`gh_held`]).
pub type HeldFn = fn(&Path, &[String]) -> Vec<(String, String)>;

pub struct Queue {
    repo: PathBuf,
    dir: PathBuf,
    send: SendFn,
    modes: Option<&'static [&'static str]>,
    refused: Refused,
    shadowed: Shadowed,
}

impl Queue {
    pub fn new(repo: &Path) -> Self {
        Self { repo: repo.to_path_buf(), dir: repo.join(".orch/queue"), send: DEFAULT_SEND, modes: None, refused: Refused::default(), shadowed: Shadowed::default() }
    }

    /// Only claim jobs of these modes; the others stay queued for a holder that can run them
    /// (a holder may support only some modes).
    pub fn set_modes(&mut self, modes: &'static [&'static str]) {
        self.modes = Some(modes);
    }

    fn accepts(&self, mode: &str) -> bool {
        self.modes.is_none_or(|m| m.contains(&mode))
    }

    pub fn with_sender(mut self, send: SendFn) -> Self {
        self.send = send;
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn say(&self, to: &str, kind: &str, text: &str) {
        (self.send)(to, kind, text);
    }

    fn emit(&self, action: &str, job: Value, run: Option<&str>, extra: Value) {
        let mut data = json!({"action": action, "job": job});
        if let (Some(d), Some(x)) = (data.as_object_mut(), extra.as_object()) {
            d.extend(x.clone());
        }
        let mut ev = NewEvent::new("queue", data);
        ev.repo = Some(self.repo.display().to_string());
        ev.run = run.filter(|r| !r.is_empty()).map(str::to_string);
        let _ = log::emit(ev);
    }

    /// Write one job atomically. Returns its id; `Err` when the job is invalid or the queue
    /// directory cannot be written (the caller then falls back to waiting for the lock).
    pub fn enqueue(&self, spec: &JobSpec) -> Result<String, String> {
        let id = new_job_id();
        let job = Job {
            id: id.clone(), mode: spec.mode.clone(), issues: spec.issues.clone(), pr: spec.pr.clone(),
            requester: spec.requester.clone(), env: spec.env.clone(),
        };
        let v = job.to_value(&crate::state_finalize::utc_now_iso());
        // Same validation as a reader applies: a job the holder would reject is never written.
        Job::parse(&v)?;
        crate::orch_dir::create(&self.dir).map_err(|e| e.to_string())?;
        let tmp = self.dir.join(format!(".tmp.{id}"));
        let put = fs::write(&tmp, format!("{v}\n")).and_then(|()| fs::rename(&tmp, self.dir.join(format!("{id}.json"))));
        if let Err(e) = put {
            let _ = fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        self.emit("enqueue", job.summary(), None, json!({}));
        Ok(id)
    }

    /// Path of job `id`, queued or claimed by any run.
    pub fn find(&self, id: &str) -> Option<PathBuf> {
        let name = format!("{id}.json");
        let queued = self.dir.join(&name);
        if queued.is_file() {
            return Some(queued);
        }
        sorted_entries(&self.dir.join("claimed")).into_iter().map(|d| d.join(&name)).find(|p| p.is_file())
    }

    /// Every valid job on disk, queued then claimed (what the `locks` projection must match).
    pub fn list(&self) -> Vec<Listed> {
        let read = |p: &Path, by: Option<String>| {
            let v = serde_json::from_str::<Value>(&fs::read_to_string(p).ok()?).ok()?;
            Some(Listed { job: Job::parse(&v).ok()?, path: p.to_path_buf(), claimed_by: by })
        };
        let json_files = |d: &Path| -> Vec<PathBuf> {
            sorted_entries(d).into_iter().filter(|p| p.is_file() && name_of(p).ends_with(".json")).collect()
        };
        let mut out: Vec<Listed> = json_files(&self.dir).iter().filter_map(|p| read(p, None)).collect();
        for d in sorted_entries(&self.dir.join("claimed")).into_iter().filter(|d| d.is_dir()) {
            let run = name_of(&d);
            out.extend(json_files(&d).iter().filter_map(|p| read(p, Some(run.clone()))));
        }
        out
    }

    /// 0 when one pid file of claimed job `file` names a live process.
    pub fn job_live(file: &Path) -> bool {
        let (Some(dir), prefix) = (file.parent(), format!("{}.", name_of(file))) else { return false };
        sorted_entries(dir).iter().any(|p| {
            let n = name_of(p);
            n.starts_with(&prefix) && n.ends_with(".pid") && pid_file_alive(p)
        })
    }

    /// Lock holders record their pid right after taking the lock; waiters read it.
    pub fn holder_mark(&self, pid: u32) {
        if crate::orch_dir::create(&self.dir).is_ok() {
            let _ = fs::write(self.dir.join("holder.pid"), format!("{pid}\n"));
        }
    }

    pub fn holder_alive(&self) -> bool {
        pid_file_alive(&self.dir.join("holder.pid"))
    }

    /// Remove `holder.pid` when it is ours.
    pub fn holder_clear(&self, pid: u32) {
        let f = self.dir.join("holder.pid");
        if read_trim(&f).is_some_and(|p| p == pid.to_string()) {
            let _ = fs::remove_file(f);
        }
    }

    /// Move a rejected job file to `bad/` and report it once (stderr; requester when readable).
    fn reject(&self, file: &Path, reason: &str) {
        let name = name_of(file);
        let v = fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let req = v
            .as_ref()
            .and_then(|v| v["requester"].as_str())
            .filter(|r| !r.is_empty() && valid_requester(r))
            .map(str::to_string);
        let bad = self.dir.join("bad");
        let moved = fs::create_dir_all(&bad).is_ok() && fs::rename(file, bad.join(&name)).is_ok();
        if !moved {
            let _ = fs::remove_file(file);
        }
        eprintln!("orch: queue: rejected {name} ({reason}), moved to {}/bad/", self.dir.display());
        let job = json!({"id": name.trim_end_matches(".json")});
        self.emit("drop", job, None, json!({"reason": "rejected"}));
        if let Some(req) = req {
            self.say(&req, "error", &format!("orch: queued job {} rejected: {reason}", name.trim_end_matches(".json")));
        }
    }

    /// Claim job file `file` for `run` (rename into `claimed/<run>/`). Done markers of an
    /// earlier attempt travel with it. `None` when another owner won.
    fn claim(&self, file: &Path, run: &str) -> Option<PathBuf> {
        let dest_dir = self.dir.join("claimed").join(run);
        fs::create_dir_all(&dest_dir).ok()?;
        let name = name_of(file);
        let dest = dest_dir.join(&name);
        fs::rename(file, &dest).ok()?;
        move_markers(file, &dest_dir, ".done");
        Some(dest)
    }

    /// At start, under the lock: move every claim of another run back to the queue, unless one
    /// of its pid files names a live process (a free lock does not prove the other run's workers
    /// are gone: #550, mkdir takeover). That claim stays and counts for dedupe.
    pub fn requeue_stale(&self, run: &str) {
        for d in sorted_entries(&self.dir.join("claimed")).into_iter().filter(|d| d.is_dir()) {
            if name_of(&d) == run {
                continue;
            }
            for f in sorted_entries(&d).into_iter().filter(|p| p.is_file() && name_of(p).ends_with(".json")) {
                if !Self::job_live(&f) {
                    self.requeue(&f, &name_of(&d));
                }
            }
            let _ = fs::remove_dir(&d);
        }
    }

    /// Move claimed job `file` of run `from` back to the queue, its done markers with it.
    pub fn requeue(&self, file: &Path, from: &str) {
        let name = name_of(file);
        if fs::rename(file, self.dir.join(&name)).is_err() {
            return;
        }
        remove_markers(file, ".pid");
        move_markers(file, &self.dir, ".done");
        eprintln!("orch: queue: requeued {name} from run {from}");
        let job = json!({"id": name.trim_end_matches(".json")});
        self.emit("enqueue", job, None, json!({"requeued_from": from}));
    }

    /// Jobs a launch was refused for: this process does not claim them again. The handle is
    /// shared with the next holder pass and read by the drain's caller.
    pub fn refused(&self) -> Refused {
        self.refused.clone()
    }

    pub fn set_refused(&mut self, refused: Refused) {
        self.refused = refused;
    }

    pub fn shadowed(&self) -> Shadowed {
        self.shadowed.clone()
    }

    /// `ids` without those a queued or claimed job still has to run.
    pub fn not_queued(&self, ids: Vec<String>) -> Vec<String> {
        let waiting: Vec<String> = self
            .list()
            .iter()
            .flat_map(|l| l.job.ids().into_iter().filter(|i| !done_marker(&l.path, i).exists()).collect::<Vec<_>>())
            .collect();
        ids.into_iter().filter(|i| !waiting.contains(i)).collect()
    }

    fn is_refused(&self, job: &str) -> bool {
        self.refused.lock().is_ok_and(|r| r.contains(job))
    }

    /// The launch of worker `id` of claimed job `file` was refused: nothing ran, so the id is
    /// not marked done. The caller requeues the job once none of its workers is left.
    pub fn refuse(&self, file: &Path, id: &str) {
        let name = name_of(file);
        let job = name.trim_end_matches(".json");
        let req = fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| Job::parse(&v).ok())
            .map(|j| j.requester)
            .unwrap_or_default();
        if let Ok(mut r) = self.refused.lock() {
            r.insert(job.to_string());
        }
        println!("summary #{id} blocked");
        eprintln!("orch: queue: #{id} not started (launch refused, reason above); job {job} stays queued");
        self.say(&req, "error", &format!("worker #{id} not started: launch refused; job {job} stays queued"));
        let _ = fs::remove_file(pid_marker(file, id));
    }

    /// `"<wid>" → run` for every id owned outside claimed job `skip`: this run's own ids, then
    /// every other claimed job's ids not yet marked done.
    fn owned_ids(&self, skip: &Path, own: &[String], run: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = own.iter().map(|i| (i.clone(), run.to_string())).collect();
        for l in self.list().into_iter().filter(|l| l.path != skip) {
            let Some(by) = l.claimed_by else { continue };
            for id in l.job.ids() {
                if !done_marker(&l.path, &id).exists() {
                    out.push((id, by.clone()));
                }
            }
        }
        out
    }

    /// Claim the oldest queued job and turn its ids into pending entries. Invalid files go to
    /// `bad/`; an id another worker owns gets one `report` to the requester; a held numeric
    /// issue gets one `error`. Dropped ids are marked done; an emptied job is deleted.
    /// `None` when nothing is queued.
    pub fn take(&self, run: &str, own: &[String], held: HeldFn) -> Option<Vec<Pending>> {
        // shortcut: files are listed once per call, so two holders racing on the same file
        // are settled by the claim rename alone (one wins, the other moves on).
        for f in sorted_entries(&self.dir).into_iter().filter(|p| p.is_file() && name_of(p).ends_with(".json")) {
            let stem = name_of(&f).trim_end_matches(".json").to_string();
            let parsed = fs::read_to_string(&f)
                .map_err(|e| e.to_string())
                .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
                .and_then(|v| Job::parse(&v));
            let job = match parsed {
                Ok(j) if j.id == stem => j,
                _ => {
                    self.reject(&f, "invalid job file");
                    continue;
                }
            };
            if !self.accepts(&job.mode) || self.is_refused(&job.id) {
                continue;
            }
            let Some(claimed) = self.claim(&f, run) else { continue };
            self.emit("claim", job.summary(), Some(run), json!({}));
            let mut owned = self.owned_ids(&claimed, own, run);
            let mut keep: Vec<String> = vec![];
            for id in job.ids() {
                // A requeued job skips ids that already ended.
                if done_marker(&claimed, &id).exists() {
                    continue;
                }
                if let Some((_, owner)) = owned.iter().find(|(i, _)| *i == id) {
                    eprintln!("orch: queue: #{id} not queued: already in run {owner}");
                    self.say(&job.requester, "report", &format!("#{id} not queued: already in run {owner}"));
                    mark_done(&claimed, &id);
                    if let (true, Ok(mut s)) = (own.contains(&id), self.shadowed.lock()) {
                        let issues = if job.mode == "ready-pickup" { vec![id.clone()] } else { vec![] };
                        let spec = JobSpec { mode: job.mode.clone(), pr: job.pr.clone(), requester: job.requester.clone(), env: job.env.clone(), issues };
                        s.push((id, spec));
                    }
                    continue;
                }
                owned.push((id.clone(), run.to_string()));
                keep.push(id);
            }
            if job.mode == "ready-pickup" {
                let nums: Vec<String> = keep.iter().filter(|i| i.bytes().all(|c| c.is_ascii_digit())).cloned().collect();
                if !nums.is_empty() {
                    for (id, by) in held(&self.repo, &nums) {
                        eprintln!("orch: queue: holding #{id} ({})", held_phrase(&by));
                        self.say(&job.requester, "error", &format!("#{id} held: {}", held_phrase(&by)));
                        mark_done(&claimed, &id);
                        keep.retain(|k| *k != id);
                    }
                }
            }
            if keep.is_empty() {
                let _ = fs::remove_file(&claimed);
                remove_markers(&claimed, ".done");
                remove_markers(&claimed, ".pid");
                self.emit("drop", job.summary(), Some(run), json!({"reason": "no runnable id"}));
                return Some(vec![]);
            }
            return Some(keep.into_iter().map(|id| Pending { file: claimed.clone(), id }).collect());
        }
        None
    }

    /// After a queued worker: summary line in the holder's log, lines to the requester, done
    /// marker, job end. `rc` is the worker's exit code.
    pub fn finalize(&self, file: &Path, id: &str, rc: i32, run: &str) {
        let req = fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| Job::parse(&v).ok())
            .map(|j| j.requester)
            .unwrap_or_default();
        if rc == 0 {
            println!("summary #{id} done");
            self.say(&req, "done", &format!("worker #{id} done"));
        } else {
            println!("summary #{id} blocked");
            self.say(&req, "error", &format!("worker #{id} blocked: exit {rc}"));
        }
        mark_done(file, id);
        let _ = fs::remove_file(pid_marker(file, id));
        self.job_maybe_end(file, run);
    }

    /// When every id of claimed job `file` is marked done, the one rename that wins removes the
    /// job and sends the requester one `report` line (ADR-018: not an outcome, no wake).
    pub fn job_maybe_end(&self, file: &Path, run: &str) {
        let Some(job) = fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| Job::parse(&v).ok())
        else {
            return;
        };
        if job.ids().iter().any(|id| !done_marker(file, id).exists()) {
            return;
        }
        let end = PathBuf::from(format!("{}.end.{}", file.display(), std::process::id()));
        if fs::rename(file, &end).is_err() {
            return;
        }
        let _ = fs::remove_file(&end);
        remove_markers(file, ".done");
        remove_markers(file, ".pid");
        self.emit("drain", job.summary(), Some(run), json!({}));
        self.say(&job.requester, "report", &format!("job {} finished in run {run}", job.id));
    }

    /// Runnable job files still queued or claimed by `run` (a job enqueued after the last drain).
    pub fn pending_after(&self, run: &str) -> usize {
        self.list().iter().filter(|l| self.accepts(&l.job.mode) && !self.is_refused(&l.job.id) && l.claimed_by.as_deref().is_none_or(|r| r == run)).count()
    }
}

fn marker(file: &Path, id: &str, ext: &str) -> PathBuf {
    PathBuf::from(format!("{}.{id}{ext}", file.display()))
}

pub fn done_marker(file: &Path, id: &str) -> PathBuf {
    marker(file, id, ".done")
}

pub fn pid_marker(file: &Path, id: &str) -> PathBuf {
    marker(file, id, ".pid")
}

pub fn mark_done(file: &Path, id: &str) {
    let _ = fs::write(done_marker(file, id), "");
}

fn markers(file: &Path, ext: &str) -> Vec<PathBuf> {
    let Some(dir) = file.parent() else { return vec![] };
    let prefix = format!("{}.", name_of(file));
    sorted_entries(dir).into_iter().filter(|p| name_of(p).starts_with(&prefix) && name_of(p).ends_with(ext)).collect()
}

fn remove_markers(file: &Path, ext: &str) {
    markers(file, ext).iter().for_each(|m| drop(fs::remove_file(m)));
}

fn move_markers(file: &Path, to_dir: &Path, ext: &str) {
    for m in markers(file, ext) {
        let _ = fs::rename(&m, to_dir.join(name_of(&m)));
    }
}

/// `orch_held_phrase`: human fragment of one held-reason token.
pub fn held_phrase(reason: &str) -> String {
    if reason == "body-fetch-failed" {
        "body fetch failed".into()
    } else if reason == "repo-unresolved" {
        "cannot resolve the GitHub repo (gh auth?)".into()
    } else if let Some(r) = reason.strip_prefix("missing:") {
        format!("blocker {} not found", if r.contains('/') { r.to_string() } else { format!("#{r}") })
    } else if reason.contains('/') {
        format!("blocked by open {reason}")
    } else {
        format!("blocked by open #{reason}")
    }
}

/// `^\s*blocked\s+by\s*:` (case-insensitive).
fn is_blocked_by_line(l: &str) -> bool {
    let lower = l.trim_start().to_ascii_lowercase();
    let Some(r) = lower.strip_prefix("blocked") else { return false };
    let after = r.trim_start();
    after.len() < r.len() && after.strip_prefix("by").is_some_and(|r| r.trim_start().starts_with(':'))
}

/// Blocker tokens of the first `Blocked by:` line of an issue body (`orch_parse_blockers`):
/// `#N` becomes `N`, `owner/repo#N` stays whole.
pub fn parse_blockers(body: &str) -> Vec<String> {
    let Some(line) = body.lines().find(|l| is_blocked_by_line(l)) else { return vec![] };
    let mut out: Vec<String> = vec![];
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let tok_char = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-');
        let start = i;
        if tok_char(b[i]) {
            let mut j = i;
            while j < b.len() && tok_char(b[j]) {
                j += 1;
            }
            // owner/repo#N
            if j < b.len() && b[j] == b'/' {
                let mut k = j + 1;
                while k < b.len() && tok_char(b[k]) {
                    k += 1;
                }
                if k > j + 1 && k < b.len() && b[k] == b'#' {
                    let mut m = k + 1;
                    while m < b.len() && b[m].is_ascii_digit() {
                        m += 1;
                    }
                    if m > k + 1 {
                        push_unique(&mut out, line[start..m].to_string());
                        i = m;
                        continue;
                    }
                }
            }
            i = j;
        } else if b[i] == b'#' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                push_unique(&mut out, line[i + 1..j].to_string());
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !v.contains(&s) {
        v.push(s);
    }
}

fn gh_out(args: &[&str]) -> Option<String> {
    let o = Command::new("gh").args(args).env_remove("GH_REPO").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// `orch_frontier_partition` for the queue: numeric ids of `ids` held by an open blocker in
/// `gh_repo`, as `(id, reason)`. A body that cannot be fetched holds the id (fail-closed).
pub fn gh_held(gh_repo: &str, ids: &[String]) -> Vec<(String, String)> {
    let mut held = vec![];
    for id in ids {
        let raw = gh_out(&["issue", "view", id, "--repo", gh_repo, "--json", "body"]).filter(|r| !r.trim().is_empty());
        let Some(raw) = raw else {
            held.push((id.clone(), "body-fetch-failed".to_string()));
            continue;
        };
        let body = serde_json::from_str::<Value>(&raw).ok().and_then(|v| v["body"].as_str().map(str::to_string)).unwrap_or_default();
        for b in parse_blockers(&body) {
            let (target, num) = b.split_once('#').filter(|(t, _)| t.contains('/')).unwrap_or((gh_repo, b.as_str()));
            let state = gh_out(&["issue", "view", num, "--repo", target, "--json", "state", "-q", ".state"]).map(|s| s.trim().to_string());
            match state.as_deref() {
                Some("CLOSED") => {}
                Some("OPEN") => {
                    held.push((id.clone(), b.clone()));
                    break;
                }
                _ => {
                    held.push((id.clone(), format!("missing:{b}")));
                    break;
                }
            }
        }
    }
    held
}

fn numeric_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

/// `gh repo view` of `root` (or the current directory): `None` without `gh`, `Some("")` when
/// the repo cannot be resolved.
fn repo_slug(root: Option<&Path>) -> Option<String> {
    let mut cmd = Command::new("gh");
    cmd.args(["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"]).env_remove("GH_REPO").stdin(Stdio::null()).stderr(Stdio::null());
    if let Some(root) = root.filter(|r| r.is_dir()) {
        cmd.current_dir(root);
    }
    match cmd.output() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Ok(o) if o.status.success() => Some(String::from_utf8_lossy(&o.stdout).trim().to_string()),
        _ => Some(String::new()),
    }
}

/// The queue's held check, unless `ORCH_FRONTIER=0`: `gh` against the repo of the queue
/// `root` (a numeric id only; the same gate as a direct run, never an inherited `GH_REPO`).
/// Without `gh`, or when the repo cannot be resolved, nothing is held: a queue is not stuck by
/// a directory that is no GitHub repo.
pub fn default_held(root: &Path, ids: &[String]) -> Vec<(String, String)> {
    if std::env::var("ORCH_FRONTIER").is_ok_and(|v| v == "0") {
        return vec![];
    }
    let numeric: Vec<String> = ids.iter().filter(|i| numeric_id(i)).cloned().collect();
    match repo_slug(Some(root)) {
        Some(slug) if !slug.is_empty() && !numeric.is_empty() => gh_held(&slug, &numeric),
        _ => vec![],
    }
}

/// The frontier gate of a direct `run --issue`: why the issue is held, if it is.
/// Skipped for a foam slug, with `ORCH_FRONTIER=0` or without `gh`. The repo comes from `root`.
pub fn direct_held(root: &Path, issue: &str) -> Option<String> {
    if !numeric_id(issue) || std::env::var("ORCH_FRONTIER").is_ok_and(|v| v == "0") {
        return None;
    }
    let slug = repo_slug(Some(root))?;
    if slug.is_empty() {
        return Some("repo-unresolved".into());
    }
    gh_held(&slug, &[issue.to_string()]).pop().map(|(_, why)| why)
}

#[cfg(test)]
#[path = "queue_tests.rs"]
pub(crate) mod tests;

/// `{id: {mode, issues, pr, requester}}` view of the files: what the projection must equal.
pub fn files_view(q: &Queue) -> Map<String, Value> {
    q.list()
        .into_iter()
        .map(|l| {
            let mut s = l.job.summary();
            s["status"] = json!(if l.claimed_by.is_some() { "claimed" } else { "queued" });
            if let Some(r) = l.claimed_by {
                s["run"] = json!(r);
            }
            (l.job.id.clone(), s)
        })
        .collect()
}

//! `fold(snapshot, events[cursor..])` (ADR-027 decisions 2, 3, 4 and 6): the snapshot
//! `proj/snapshot.json`, the `agents/`, `inbox/` and `runs/` caches written from it in
//! their old shapes, and the `v: 1` feed view. Nothing here is a store: delete `proj/` and
//! the caches and the next `cdamux proj` folds the log again to the same files.

use crate::events::EventsError;
use crate::log;
use crate::state::{valid_state_id, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

/// Lines of `cdamux proj locks`: per repo, its holders then its queue (oldest job first).
pub fn locks_lines(locks: &BTreeMap<String, RepoLocks>) -> Vec<String> {
    let mut out = vec![];
    for (repo, l) in locks {
        out.push(repo.clone());
        for (name, h) in &l.holders {
            out.push(format!("  {name} lock  run {}  {}", h.run, h.path));
        }
        for (id, j) in &l.queue {
            let what = if j.mode == "pr-fix" { format!("pr {}", j.pr) } else { format!("issues {}", j.issues.join(",")) };
            let by = j.run.as_deref().map(|r| format!("  by run {r}")).unwrap_or_default();
            out.push(format!("  job {id}  {}  {}  {what}  requester {}{by}", j.status, j.mode, j.requester));
        }
    }
    out
}

/// A snapshot is written once this many events were folded since the last one.
pub const SNAPSHOT_EVERY: usize = 500;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Last `seq` folded; retention may drop segments up to it.
    pub cursor: u64,
    /// Last `seq` folded per writer (`actor.client`, else `actor.agent`).
    pub writers: BTreeMap<String, u64>,
    /// `agents/<id>.json` documents.
    pub agents: BTreeMap<String, Value>,
    /// Inbox lines per recipient; `acked` marks what `msg.ack` read.
    pub inbox: BTreeMap<String, Vec<Value>>,
    /// `runs/<id>.json` documents (`OrchGraphFile` shape).
    pub runs: BTreeMap<String, Value>,
    /// Lock holders and job queue per repo (fold of `lock` and `queue`, ADR-032): the cache
    /// is `<repo>/.orch/orch.lock.run` and `.orch/queue/`.
    #[serde(default)]
    pub locks: BTreeMap<String, RepoLocks>,
}

/// Holders (`run`, `merge`) and queued or claimed jobs of one repo.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoLocks {
    pub holders: BTreeMap<String, LockHolder>,
    pub queue: BTreeMap<String, QueueJob>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LockHolder {
    pub run: String,
    pub path: String,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueJob {
    pub mode: String,
    pub issues: Vec<String>,
    pub pr: String,
    pub requester: String,
    /// `queued`, or `claimed` by `run`.
    pub status: String,
    pub run: Option<String>,
}

impl QueueJob {
    fn from_event(job: &Value) -> Self {
        let s = |k: &str| job.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let issues = job["issues"].as_array().map(|a| a.iter().filter_map(|i| i.as_str().map(str::to_string)).collect());
        Self { mode: s("mode"), issues: issues.unwrap_or_default(), pr: s("pr"), requester: s("requester"), status: "queued".into(), run: None }
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn set_text(rec: &mut Value, key: &str, v: Option<&str>) {
    if let Some(v) = v {
        rec[key] = json!(v);
    }
}

impl Snapshot {
    /// Fold `events` (any order of types; unknown ones only advance the cursor). An event
    /// at or before the cursor is skipped, so folding twice is folding once.
    pub fn fold(&mut self, events: &[Value]) {
        for ev in events {
            let seq = ev["seq"].as_u64().unwrap_or(0);
            if seq <= self.cursor {
                continue;
            }
            self.cursor = seq;
            let actor = &ev["actor"];
            if let Some(w) = text(actor, "client").or_else(|| text(actor, "agent")) {
                self.writers.insert(w.to_string(), seq);
            }
            let (d, kind) = (&ev["data"], ev["type"].as_str().unwrap_or(""));
            let agent = text(d, "agent").or_else(|| text(actor, "agent"));
            match (kind, agent) {
                ("agent.spawn", Some(id)) => {
                    let rec = self.agent(id);
                    for k in ["client", "host", "role", "parent", "cwd", "name"] {
                        set_text(rec, k, text(d, k));
                    }
                    set_text(rec, "run", text(ev, "run"));
                    self.run_node(ev, id, "");
                }
                ("agent.status", Some(id)) => {
                    let status = text(d, "status");
                    let rec = self.agent(id);
                    set_text(rec, "status", status);
                    set_text(rec, "role", text(actor, "role"));
                    set_text(rec, "parent", text(d, "parent"));
                    self.run_node(ev, id, text(d, "phase").or(status).unwrap_or(""));
                }
                ("agent.archive", Some(id)) => {
                    self.agents.remove(id);
                }
                ("run.start", _) | ("run.end", _) => {
                    let Some(id) = text(ev, "run") else { continue };
                    let run = self.run(id);
                    set_text(run, "repo", text(ev, "repo"));
                    if kind == "run.start" {
                        run["status"] = json!("running");
                    } else {
                        let end = text(d, "status").unwrap_or("done");
                        run["status"] = json!(if end == "ok" { "done" } else { end });
                    }
                }
                ("msg", _) => {
                    let Some(to) = text(d, "to").filter(|t| valid_state_id(t)) else { continue };
                    let mut line = Map::new();
                    line.insert("id".into(), d["id"].clone());
                    line.insert("ts".into(), json!(ev["ts"].as_u64().unwrap_or(0) / 1000));
                    for k in ["from", "to", "kind", "text", "ref"] {
                        if let Some(v) = d.get(k).filter(|v| !v.is_null()) {
                            line.insert(k.into(), v.clone());
                        }
                    }
                    self.inbox.entry(to.to_string()).or_default().push(Value::Object(line));
                }
                ("msg.ack", _) => {
                    let id = d["id"].clone();
                    let by = text(d, "by");
                    for line in self.inbox.iter_mut().filter(|(to, _)| by.is_none_or(|b| b == to.as_str())).flat_map(|(_, l)| l) {
                        if line["id"] == id {
                            line["acked"] = json!(true);
                        }
                    }
                }
                ("lock", _) => self.fold_lock(ev),
                ("queue", _) => self.fold_queue(ev),
                _ => {}
            }
        }
    }

    fn fold_lock(&mut self, ev: &Value) {
        let d = &ev["data"];
        let (Some(name), Some(action), Some(path)) = (text(d, "name"), text(d, "action"), text(d, "path")) else { return };
        // The lock module stamps no repo: it is the part of the path before `/.orch/`.
        let Some(repo) = text(ev, "repo").map(str::to_string).or_else(|| path.find("/.orch/").map(|i| path[..i].to_string())) else { return };
        let run = text(ev, "run").unwrap_or("unknown");
        let locks = self.locks.entry(repo.clone()).or_default();
        match action {
            "acquire" => {
                locks.holders.insert(name.into(), LockHolder { run: run.into(), path: path.into() });
            }
            "release" => {
                locks.holders.remove(name);
            }
            _ => {}
        }
        self.prune_locks(&repo);
    }

    fn fold_queue(&mut self, ev: &Value) {
        let d = &ev["data"];
        let (Some(repo), Some(action), Some(id)) = (text(ev, "repo"), text(d, "action"), text(&d["job"], "id")) else { return };
        let locks = self.locks.entry(repo.to_string()).or_default();
        match action {
            "enqueue" => {
                // A requeue names only the id: the job keeps what its claim recorded.
                let job = locks.queue.entry(id.into()).or_insert_with(|| QueueJob::from_event(&d["job"]));
                job.status = "queued".into();
                job.run = None;
            }
            "claim" => {
                let job = locks.queue.entry(id.into()).or_insert_with(|| QueueJob::from_event(&d["job"]));
                job.status = "claimed".into();
                job.run = text(ev, "run").map(str::to_string);
            }
            "drop" | "drain" => {
                locks.queue.remove(id);
            }
            _ => {}
        }
        self.prune_locks(repo);
    }

    fn prune_locks(&mut self, repo: &str) {
        if self.locks.get(repo).is_some_and(|l| l.holders.is_empty() && l.queue.is_empty()) {
            self.locks.remove(repo);
        }
    }

    fn agent(&mut self, id: &str) -> &mut Value {
        self.agents.entry(id.to_string()).or_insert_with(|| json!({ "id": id }))
    }

    fn run(&mut self, id: &str) -> &mut Value {
        self.runs.entry(id.to_string()).or_insert_with(|| {
            json!({"run_id": id, "repo": "", "updated_at": "", "nodes": [], "edges": [], "status": null, "ended_at": null})
        })
    }

    /// An agent of a run is a node of its graph (`phase` is the last status phase).
    fn run_node(&mut self, ev: &Value, agent: &str, phase: &str) {
        let Some(run) = text(ev, "run") else { return };
        let status = self.agents.get(agent).and_then(|a| text(a, "status")).unwrap_or("").to_string();
        let message = self.agents.get(agent).and_then(|a| text(a, "name")).unwrap_or("").to_string();
        let parent = self.agents.get(agent).and_then(|a| text(a, "parent")).map(str::to_string);
        let nodes = self.run(run)["nodes"].as_array_mut().expect("nodes is an array");
        let node = json!({"id": agent, "kind": "agent", "phase": phase, "status": status, "message": message, "parent": parent});
        match nodes.iter_mut().find(|n| n["id"] == agent) {
            Some(n) => *n = node,
            None => nodes.push(node),
        }
    }

    /// Load `proj/snapshot.json`. Missing, unreadable or ahead of the log (reset home):
    /// start again from nothing.
    pub fn load(home: &Path) -> Self {
        std::fs::read_to_string(home.join("proj/snapshot.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Self>(&t).ok())
            .filter(|s| s.cursor <= log::last_seq(&home.join("log")))
            .unwrap_or_default()
    }

    fn save(&self, home: &Path) -> io::Result<()> {
        write_atomic(&home.join("proj/snapshot.json"), &serde_json::to_vec(self)?)
    }
}

/// Fold what the log gained since the stored snapshot. The snapshot is rewritten when
/// `force` or [`SNAPSHOT_EVERY`] events were folded; a write that fails is not an error
/// (the folded state is still returned, and retention keeps the older cursor).
pub fn refresh(home: &Path, force: bool) -> Snapshot {
    let mut snap = Snapshot::load(home);
    let new = log::read_since(&home.join("log"), snap.cursor);
    snap.fold(&new);
    if force || new.len() >= SNAPSHOT_EVERY {
        let _ = snap.save(home);
    }
    snap
}

/// Write the cache files that do not exist yet, in the shapes the readers know:
/// `agents/<id>.json`, `runs/<id>.json`, `inbox/<id>.jsonl` with its `.cursor` (byte offset
/// past the last acked line). A file already there is never overwritten: the live writers
/// own richer records than the log carries. Returns the number of files written.
pub fn write_caches(snap: &Snapshot, home: &Path) -> io::Result<usize> {
    let mut written = 0;
    let mut put = |path: std::path::PathBuf, bytes: &[u8]| -> io::Result<()> {
        if !path.exists() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            write_atomic(&path, bytes)?;
            written += 1;
        }
        Ok(())
    };
    for (id, doc) in snap.agents.iter().filter(|(id, _)| valid_state_id(id)) {
        put(home.join(format!("agents/{id}.json")), serde_json::to_string_pretty(doc)?.as_bytes())?;
    }
    for (id, doc) in snap.runs.iter().filter(|(id, _)| valid_state_id(id)) {
        put(home.join(format!("runs/{id}.json")), serde_json::to_string_pretty(doc)?.as_bytes())?;
    }
    for (to, lines) in &snap.inbox {
        let (mut body, mut cursor) = (String::new(), 0);
        for line in lines {
            let mut l = line.clone();
            let acked = l.as_object_mut().is_some_and(|o| o.remove("acked").is_some());
            body.push_str(&format!("{l}\n"));
            if acked {
                cursor = body.len();
            }
        }
        let path = home.join(format!("inbox/{to}.jsonl"));
        if !path.exists() {
            put(home.join(format!("inbox/{to}.cursor")), cursor.to_string().as_bytes())?;
            put(path, body.as_bytes())?;
        }
    }
    Ok(written)
}

/// The `v: 1` feed as a view of the log: the items `events::emit` wrote, rebuilt from the
/// v2 events. `cursor` is the event `seq`; types with no v1 shape are skipped, so cursors
/// have gaps.
pub struct V1View {
    dir: std::path::PathBuf,
    since: u64,
    cursor: u64,
    started: bool,
    roles: BTreeMap<String, String>,
}

impl V1View {
    pub fn new(since: u64) -> Result<Self, EventsError> {
        Ok(Self::at(log::log_dir()?, since))
    }

    fn at(dir: std::path::PathBuf, since: u64) -> Self {
        Self { dir, since, cursor: 0, started: false, roles: BTreeMap::new() }
    }

    /// Items after the last one returned (after `since` on the first call). The first call
    /// reads the whole log: agent roles come from earlier events.
    pub fn poll(&mut self) -> Result<Vec<Value>, EventsError> {
        let last = log::last_seq(&self.dir);
        let events = log::read_since(&self.dir, self.cursor);
        if !self.started {
            if self.since > last {
                return Err(EventsError::Ahead { since: self.since, last });
            }
            let oldest = log::first_seq(&self.dir).unwrap_or(0);
            if self.since > 0 && oldest > self.since + 1 {
                return Err(EventsError::Expired { since: self.since, oldest });
            }
            self.started = true;
        } else if self.cursor > last {
            return Err(EventsError::Ahead { since: self.cursor, last });
        }
        let mut out = Vec::new();
        for ev in &events {
            let seq = ev["seq"].as_u64().unwrap_or(0);
            self.cursor = self.cursor.max(seq);
            if let (Some(a), Some(r)) = (text(&ev["data"], "agent").or_else(|| text(&ev["actor"], "agent")), text(&ev["data"], "role").or_else(|| text(&ev["actor"], "role"))) {
                self.roles.insert(a.to_string(), r.to_string());
            }
            if seq > self.since {
                out.extend(to_v1(ev, &self.roles));
            }
        }
        self.since = self.since.max(self.cursor);
        Ok(out)
    }
}

/// The v1 item of a v2 event, the inverse of [`log::from_v1`]; `None` for a type v1 never
/// carried. v1 journaled only an orchestrator's inbox and never a `report`.
fn to_v1(ev: &Value, roles: &BTreeMap<String, String>) -> Option<Value> {
    let (d, actor) = (&ev["data"], &ev["actor"]);
    let agent = text(d, "agent").or_else(|| text(actor, "agent"));
    let role = || text(actor, "role").or_else(|| text(d, "role")).or_else(|| roles.get(agent?).map(String::as_str));
    let mut item = json!({"v": 1, "cursor": ev["seq"].as_u64()?.to_string(), "ts": ev["ts"].as_u64()? / 1000});
    let copy = |item: &mut Value, keys: &[&str]| {
        for k in keys {
            if let Some(v) = d.get(*k).filter(|v| !v.is_null()) {
                item[*k] = v.clone();
            }
        }
    };
    match ev["type"].as_str()? {
        "msg" => {
            if text(d, "kind") == Some("report") || roles.get(text(d, "to")?).is_some_and(|r| r == "worker") {
                return None;
            }
            item["type"] = json!("msg");
            copy(&mut item, &["id", "from", "to", "kind", "text", "ref"]);
            if let Some(h) = text(d, "kind").and_then(crate::events::needs_human) {
                item["needs_human"] = json!(h);
            }
        }
        "msg.alert" => {
            item["type"] = json!("msg");
            copy(&mut item, &["id", "from", "to", "kind", "text", "no_inbox"]);
        }
        "msg.answered" => {
            item["type"] = json!("msg");
            item["kind"] = json!("answer");
            copy(&mut item, &["id", "from", "to", "ref", "answered_by"]);
        }
        "agent.status" => {
            item["type"] = json!("status");
            item["agent"] = json!(agent?);
            item["status"] = d["status"].clone();
            item["prev"] = d.get("prev").cloned().unwrap_or(Value::Null);
            copy(&mut item, &["parent"]);
            set_text(&mut item, "role", role());
        }
        "agent.turn" if d["tool_only"] == true => {
            item["type"] = json!("status");
            item["agent"] = json!(agent?);
            item["status"] = d.get("status").cloned().unwrap_or_else(|| json!("idle"));
            item["prev"] = item["status"].clone();
            copy(&mut item, &["turn_id", "tool_only", "parent"]);
            set_text(&mut item, "role", role());
        }
        "agent.turn" if d["feed"] == "agent_reply" => {
            item["type"] = json!("agent_reply");
            item["agent"] = json!(agent?);
            copy(&mut item, &["text", "turn_id", "truncated", "parent"]);
            set_text(&mut item, "role", role());
        }
        "agent.turn" => {
            item["type"] = json!("reply");
            item["agent"] = json!(agent?);
            copy(&mut item, &["text", "turn_id", "truncated"]);
        }
        "agent.spawn" | "agent.archive" | "agent.exit" => {
            item["type"] = json!("lifecycle");
            item["agent"] = json!(agent?);
            item["event"] = match ev["type"].as_str()? {
                "agent.spawn" => json!("spawn"),
                "agent.archive" => json!("archive"),
                _ => json!(text(d, "event").unwrap_or("kill")),
            };
            copy(&mut item, &["role", "parent", "host"]);
            if item.get("role").is_none() {
                set_text(&mut item, "role", role());
            }
        }
        "human" => {
            item["type"] = json!("human");
            copy(&mut item, &["id", "agent", "from", "text", "role", "parent", "by_agent"]);
        }
        "delivered" => {
            item["type"] = json!("delivered");
            copy(&mut item, &["id", "agent", "role", "parent"]);
        }
        "board.card" => {
            item["type"] = json!("board.card");
            copy(&mut item, &["card", "column", "foam_status", "live", "pr"]);
        }
        "board.scope" => {
            item["type"] = json!("board.scope");
            item["card"] = Value::Null;
            copy(&mut item, &["scope"]);
        }
        _ => return None,
    }
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{append_at, NewEvent};

    const MIB8: u64 = 8 << 20;

    /// A small history: an orchestrator and a worker of run r-1, one ask the orchestrator
    /// read, one unread, a worker-inbox line and a report.
    fn history(home: &Path) {
        let log = home.join("log");
        let put = |ts: u64, ev: NewEvent| drop(append_at(&log, ev, ts, MIB8).unwrap());
        let on = |mut ev: NewEvent, run: &str| {
            ev.run = Some(run.into());
            ev.repo = Some("/repo".into());
            ev
        };
        put(1_000, NewEvent::new("agent.spawn", json!({"agent": "a-orch", "role": "orchestrator", "host": "claude"})).client("cdamux").actor_agent("a-orch"));
        put(2_000, on(NewEvent::new("run.start", json!({"mode": "auto"})), "r-1"));
        put(3_000, on(NewEvent::new("agent.spawn", json!({"agent": "a-w1", "client": "claude", "role": "worker", "parent": "a-orch", "name": "719"})).client("orch").actor_agent("a-w1"), "r-1"));
        put(4_000, on(NewEvent::new("agent.status", json!({"status": "working", "phase": "impl", "source": "orch"})).client("orch").actor_agent("a-w1"), "r-1"));
        put(5_000, NewEvent::new("msg", json!({"id": "m-1", "from": "a-w1", "to": "a-orch", "kind": "ask", "text": "which db?"})).client("cdamux"));
        put(6_000, NewEvent::new("msg", json!({"id": "m-2", "from": "a-w1", "to": "a-orch", "kind": "done", "text": "done", "ref": "m-1"})).client("cdamux"));
        put(7_000, NewEvent::new("msg.ack", json!({"id": "m-1", "by": "a-orch"})).client("cdamux"));
        put(8_000, NewEvent::new("msg", json!({"id": "m-3", "from": "a-orch", "to": "a-w1", "kind": "answer", "text": "pg"})).client("cdamux"));
        put(9_000, NewEvent::new("msg", json!({"id": "m-4", "from": "a-w1", "to": "a-orch", "kind": "report", "text": "r"})).client("cdamux"));
        put(10_000, NewEvent::new("agent.status", json!({"status": "done", "prev": "working", "parent": "a-orch"})).client("cdamux").actor_agent("a-w1"));
        put(11_000, on(NewEvent::new("run.end", json!({"status": "ok"})), "r-1"));
        put(12_000, NewEvent::new("task.create", json!({"id": "t1"})));
    }

    fn read(path: std::path::PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn caches_rebuild_from_an_empty_home_to_the_golden_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        history(home);
        let snap = refresh(home, true);
        assert_eq!(snap.cursor, 12);
        // 2 agents, 1 run, 2 inboxes (lines + cursor each).
        assert_eq!(write_caches(&snap, home).unwrap(), 7);

        let agent: Value = serde_json::from_str(&read(home.join("agents/a-w1.json"))).unwrap();
        assert_eq!(
            agent,
            json!({"id": "a-w1", "client": "claude", "role": "worker", "parent": "a-orch", "name": "719", "run": "r-1", "status": "done"})
        );
        let run: Value = serde_json::from_str(&read(home.join("runs/r-1.json"))).unwrap();
        assert_eq!(
            run,
            json!({
                "run_id": "r-1", "repo": "/repo", "updated_at": "", "edges": [], "ended_at": null, "status": "done",
                // The node follows the events that carry the run (the `done` status has none).
                "nodes": [{"id": "a-w1", "kind": "agent", "phase": "impl", "status": "working", "message": "719", "parent": "a-orch"}]
            })
        );
        // Inbox lines in the Message shape; the cursor sits past the acked line only.
        let inbox = read(home.join("inbox/a-orch.jsonl"));
        let lines: Vec<&str> = inbox.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], r#"{"from":"a-w1","id":"m-1","kind":"ask","text":"which db?","to":"a-orch","ts":5}"#);
        assert_eq!(read(home.join("inbox/a-orch.cursor")), (lines[0].len() + 1).to_string());
        assert_eq!(read(home.join("inbox/a-w1.cursor")), "0");

        // Delete every cache and proj/: the same files come back, and nothing is rewritten.
        let before: Vec<String> = ["agents/a-w1.json", "runs/r-1.json", "inbox/a-orch.jsonl", "inbox/a-orch.cursor"].iter().map(|p| read(home.join(p))).collect();
        for d in ["agents", "runs", "inbox", "proj"] {
            std::fs::remove_dir_all(home.join(d)).unwrap();
        }
        let again = refresh(home, true);
        assert_eq!(again, snap);
        assert_eq!(write_caches(&again, home).unwrap(), 7);
        let after: Vec<String> = ["agents/a-w1.json", "runs/r-1.json", "inbox/a-orch.jsonl", "inbox/a-orch.cursor"].iter().map(|p| read(home.join(p))).collect();
        assert_eq!(before, after);
        assert_eq!(write_caches(&again, home).unwrap(), 0);
    }

    #[test]
    fn snapshots_every_500_events_and_resumes_from_the_cursor() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let log = home.join("log");
        for i in 0..SNAPSHOT_EVERY - 1 {
            append_at(&log, NewEvent::new("future.thing", json!({})), i as u64, MIB8).unwrap();
        }
        assert_eq!(refresh(home, false).cursor, 499);
        assert!(!home.join("proj/snapshot.json").exists(), "under 500 events: nothing written");
        append_at(&log, NewEvent::new("future.thing", json!({})), 1, MIB8).unwrap();
        assert_eq!(refresh(home, false).cursor, 500);
        assert_eq!(Snapshot::load(home).cursor, 500, "500th event writes the snapshot");
        append_at(&log, NewEvent::new("msg", json!({"id": "m-9", "to": "a-x", "from": "a-y", "kind": "ask", "text": "t"})), 2, MIB8).unwrap();
        let s = refresh(home, false);
        assert_eq!((s.cursor, s.inbox["a-x"].len()), (501, 1));
        // A snapshot ahead of a reset log is dropped.
        std::fs::remove_dir_all(&log).unwrap();
        assert_eq!(Snapshot::load(home), Snapshot::default());
    }

    #[test]
    fn v1_view_matches_the_v1_fixture() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        history(home);
        let log = home.join("log");
        let put = |ts: u64, ev: NewEvent| drop(append_at(&log, ev, ts, MIB8).unwrap());
        put(13_000, NewEvent::new("agent.turn", json!({"phase": "end", "turn_id": "g1", "text": "All merged."})).actor_agent("a-orch"));
        put(14_000, NewEvent::new("agent.turn", json!({"phase": "end", "turn_id": "g2", "tool_only": true, "status": "idle"})).actor_agent("a-orch"));
        put(15_000, NewEvent::new("board.scope", json!({"scope": "all"})));
        put(16_000, NewEvent::new("agent.exit", json!({"agent": "a-w1", "event": "finalize"})));
        let mut view = V1View::at(log.clone(), 0);
        let lines: Vec<String> = view.poll().unwrap().iter().map(Value::to_string).collect();
        let golden = [
            r#"{"cursor":"1","host":"claude","role":"orchestrator","ts":1,"type":"lifecycle","event":"spawn","agent":"a-orch","v":1}"#,
            r#"{"cursor":"3","agent":"a-w1","event":"spawn","parent":"a-orch","role":"worker","ts":3,"type":"lifecycle","v":1}"#,
            r#"{"cursor":"4","agent":"a-w1","prev":null,"role":"worker","status":"working","ts":4,"type":"status","v":1}"#,
            r#"{"cursor":"5","from":"a-w1","id":"m-1","kind":"ask","needs_human":false,"text":"which db?","to":"a-orch","ts":5,"type":"msg","v":1}"#,
            r#"{"cursor":"6","from":"a-w1","id":"m-2","kind":"done","ref":"m-1","text":"done","to":"a-orch","ts":6,"type":"msg","v":1}"#,
            r#"{"cursor":"10","agent":"a-w1","parent":"a-orch","prev":"working","role":"worker","status":"done","ts":10,"type":"status","v":1}"#,
            r#"{"cursor":"13","agent":"a-orch","text":"All merged.","ts":13,"turn_id":"g1","type":"reply","v":1}"#,
            r#"{"cursor":"14","agent":"a-orch","prev":"idle","role":"orchestrator","status":"idle","tool_only":true,"ts":14,"turn_id":"g2","type":"status","v":1}"#,
            r#"{"card":null,"cursor":"15","scope":"all","ts":15,"type":"board.scope","v":1}"#,
            r#"{"agent":"a-w1","cursor":"16","event":"finalize","role":"worker","ts":16,"type":"lifecycle","v":1}"#,
        ];
        // serde_json orders keys alphabetically: compare as values, line by line.
        let as_values = |ls: &[String]| ls.iter().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>();
        let want: Vec<String> = golden.iter().map(|s| s.to_string()).collect();
        assert_eq!(as_values(&lines), as_values(&want));
        // Gaps in the cursors (skipped types) are fine; a cursor reads after itself only.
        assert!(view.poll().unwrap().is_empty());
        let mut after = V1View::at(log.clone(), 10);
        assert_eq!(after.poll().unwrap().len(), 4);
        assert_eq!(V1View::at(log.clone(), 99).poll(), Err(EventsError::Ahead { since: 99, last: 16 }));
    }
}

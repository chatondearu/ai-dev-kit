//! Task graph (ADR-029): tasks and edges are `task.*` events in the log (ADR-027);
//! [`Tasks`] is the `tasks` projection, a fold of them. Ids are ULIDs; `github_issue` and
//! `card` are attributes. A `depends` edge `from → to` means `from` waits for `to`.

use crate::log::{self, NewEvent};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;

/// A task in one of these states no longer gates its dependents.
pub fn is_terminal(status: &str) -> bool {
    matches!(status, "done" | "failed" | "cancelled" | "skipped")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub status: String,
    /// `verify`, `integrate` or `review`; none for an issue task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github_issue: Option<u64>,
    /// Id of the task inside the `task plan` file that created it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Agent id holding the claim, until `lease_until` (epoch ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease_until: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steer: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Default)]
pub struct Tasks {
    pub tasks: BTreeMap<String, Task>,
    pub edges: Vec<Edge>,
}

fn id_of(v: &Value) -> Option<&str> {
    v["data"]["id"].as_str().or(v["task"].as_str())
}

impl Tasks {
    /// Fold `task.*` events (any order of types, `seq` order within the slice).
    pub fn fold(events: &[Value]) -> Self {
        let mut out = Self::default();
        for v in events {
            let (Some(kind), d) = (v["type"].as_str(), &v["data"]) else { continue };
            let ts = v["ts"].as_u64().unwrap_or(0);
            match kind {
                "task.create" => {
                    let Some(id) = id_of(v) else { continue };
                    out.tasks.entry(id.to_string()).or_insert_with(|| {
                        let mut t = Task { id: id.to_string(), status: "pending".into(), ..Task::default() };
                        t.run = v["run"].as_str().map(str::to_string);
                        t.repo = v["repo"].as_str().map(str::to_string);
                        t.parent = d["parent"].as_str().map(str::to_string);
                        t.apply(d);
                        t
                    });
                }
                "task.update" => {
                    if let Some(t) = id_of(v).and_then(|id| out.tasks.get_mut(id)) {
                        t.apply(d);
                    }
                }
                "task.claim" => {
                    if let Some(t) = id_of(v).and_then(|id| out.tasks.get_mut(id)) {
                        t.owner = d["owner"].as_str().map(str::to_string);
                        t.lease_until = Some(ts + d["lease_ms"].as_u64().unwrap_or(0));
                        if t.status == "pending" {
                            t.status = "running".into();
                        }
                    }
                }
                "task.release" => {
                    if let Some(t) = id_of(v).and_then(|id| out.tasks.get_mut(id)) {
                        (t.owner, t.lease_until) = (None, None);
                    }
                }
                "task.steer" => {
                    if let (Some(t), Some(text)) = (id_of(v).and_then(|id| out.tasks.get_mut(id)), d["text"].as_str()) {
                        t.steer.push(text.to_string());
                    }
                }
                "task.edge" => {
                    let s = |k: &str| d[k].as_str().map(str::to_string);
                    if let (Some(from), Some(to)) = (s("from"), s("to")) {
                        let e = Edge { from, to, kind: s("type").unwrap_or_else(|| "depends".into()) };
                        if !out.edges.contains(&e) {
                            out.edges.push(e);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The projection of `$CDAMUX_HOME/log`; empty when there is none.
    pub fn load() -> Self {
        log::log_dir().map(|dir| Self::fold(&log::read_since(&dir, 0))).unwrap_or_default()
    }

    /// An edge end is a task id, or `#<n>` (a `Blocked by:` ref) naming the task whose
    /// `github_issue` is `n`. `task plan` sub-tasks carry the issue too (they have a `key`):
    /// the issue-level task, without a `key`, wins over them.
    fn resolve(&self, r: &str) -> Option<&Task> {
        match r.strip_prefix('#').map(str::parse::<u64>) {
            Some(Ok(n)) => {
                let mut of_issue = self.tasks.values().filter(|t| t.github_issue == Some(n));
                let first = of_issue.next()?;
                if first.key.is_none() {
                    return Some(first);
                }
                of_issue.find(|t| t.key.is_none()).or(Some(first))
            }
            _ => self.tasks.get(r),
        }
    }

    /// Non-terminal tasks that `id` waits for. A ref no task answers to gates nothing: it
    /// could never become terminal.
    pub fn blockers(&self, id: &str) -> Vec<&str> {
        self.edges
            .iter()
            .filter(|e| e.kind == "depends" && e.from == id)
            .filter_map(|e| self.resolve(&e.to))
            .filter(|t| !is_terminal(&t.status))
            .map(|t| t.id.as_str())
            .collect()
    }

    pub fn is_blocked(&self, id: &str) -> bool {
        !self.blockers(id).is_empty()
    }

    /// Task held by `agent` (a worker id) under a live lease, not terminal, newest first.
    pub fn owned_by(&self, agent: &str) -> Option<&Task> {
        let now = log::now_millis();
        self.tasks.values().rev().find(|t| {
            t.owner.as_deref() == Some(agent) && !is_terminal(&t.status) && t.lease_until.is_some_and(|l| l > now)
        })
    }

    /// Id of the open task of foam card `card`.
    pub fn open_for_card(&self, card: &str) -> Option<&str> {
        self.tasks.values().find(|t| t.card.as_deref() == Some(card) && !is_terminal(&t.status)).map(|t| t.id.as_str())
    }

    /// JSON of the `tasks` projection: each task gains `blocked_by` (its open blockers).
    pub fn to_json(&self) -> Value {
        let tasks: Vec<Value> = self
            .tasks
            .values()
            .map(|t| {
                let mut v = serde_json::to_value(t).unwrap_or_default();
                v["blocked_by"] = json!(self.blockers(&t.id));
                v
            })
            .collect();
        json!({ "tasks": tasks, "edges": self.edges })
    }

    /// One line per task, then the edges: the human view of `cdamux proj tasks`.
    pub fn to_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .tasks
            .values()
            .map(|t| {
                let mut l = format!("{} · {} · {}", t.id, t.status, t.title);
                if let Some(n) = t.github_issue {
                    l.push_str(&format!(" · #{n}"));
                }
                if let Some(c) = &t.card {
                    l.push_str(&format!(" · card {c}"));
                }
                let b = self.blockers(&t.id);
                if !b.is_empty() {
                    l.push_str(&format!(" · blocked by {}", b.join(",")));
                }
                l
            })
            .collect();
        lines.extend(self.edges.iter().map(|e| format!("edge {} --{}→ {}", e.from, e.kind, e.to)));
        lines
    }
}

impl Task {
    /// Merge the attributes a `task.create` / `task.update` payload names.
    fn apply(&mut self, d: &Value) {
        let s = |k: &str| d[k].as_str().map(str::to_string);
        if let Some(v) = s("title") {
            self.title = v;
        }
        if let Some(v) = s("status") {
            self.status = v;
        }
        for (field, key) in [(&mut self.card, "card"), (&mut self.kind, "kind"), (&mut self.key, "key"), (&mut self.message, "message"), (&mut self.checks, "checks"), (&mut self.pr_state, "pr_state")] {
            if let Some(v) = s(key) {
                *field = Some(v);
            }
        }
        if let Some(v) = d["github_issue"].as_u64() {
            self.github_issue = Some(v);
        }
        if let Some(v) = d["pr"].as_u64() {
            self.pr = Some(v);
        }
        if let Some(v) = d["cost"].as_f64() {
            self.cost = Some(v);
        }
    }
}

/// `#<n>` refs of every `Blocked by:` line of `text` (a bullet or `**` prefix is fine).
pub fn parse_blocked_by(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let l = line.trim_start_matches(['-', '*', '>', ' ']);
        if !l.to_ascii_lowercase().starts_with("blocked by:") {
            continue;
        }
        let mut rest = &l["blocked by:".len()..];
        while let Some(i) = rest.find('#') {
            rest = &rest[i + 1..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() && !out.iter().any(|r| r[1..] == digits) {
                out.push(format!("#{digits}"));
            }
        }
    }
    out
}

/// Attributes of a task to create.
#[derive(Debug, Default)]
pub struct NewTask {
    pub title: String,
    pub github_issue: Option<u64>,
    pub card: Option<String>,
    pub run: Option<String>,
    pub repo: Option<String>,
    pub parent: Option<String>,
    /// Issue or card text: its `Blocked by:` lines become `depends` edges, once, here.
    pub body: Option<String>,
    /// Plan-local fields kept on the event (`key`, `paths`, `tier`).
    pub extra: Map<String, Value>,
}

fn event(kind: &str, data: Value, task: Option<&str>, run: Option<&str>) -> NewEvent {
    let mut ev = NewEvent::new(kind, data).client("cdamux");
    if let Some(a) = std::env::var("CDAMUX_AGENT_ID").ok().filter(|v| !v.is_empty()) {
        ev = ev.actor_agent(&a);
    }
    (ev.task, ev.run) = (task.map(str::to_string), run.map(str::to_string));
    ev
}

/// `task.create` (and one `task.edge` per `Blocked by:` ref of the body). Returns the id.
pub fn create(t: NewTask) -> io::Result<String> {
    let id = log::new_id();
    let mut data = t.extra;
    data.insert("id".into(), json!(id));
    data.insert("title".into(), json!(t.title));
    data.insert("status".into(), json!("pending"));
    if let Some(n) = t.github_issue {
        data.insert("github_issue".into(), json!(n));
    }
    for (k, v) in [("card", &t.card), ("parent", &t.parent)] {
        if let Some(v) = v {
            data.insert(k.into(), json!(v));
        }
    }
    let mut ev = event("task.create", Value::Object(data), Some(&id), t.run.as_deref());
    ev.repo = t.repo;
    log::append(ev)?;
    for blocker in t.body.as_deref().map(parse_blocked_by).unwrap_or_default() {
        edge(&id, &blocker, "depends", t.run.as_deref())?;
    }
    Ok(id)
}

pub fn update(id: &str, fields: Map<String, Value>) -> io::Result<()> {
    let mut fields = fields;
    fields.insert("id".into(), json!(id));
    log::append(event("task.update", Value::Object(fields), Some(id), None)).map(|_| ())
}

pub fn edge(from: &str, to: &str, kind: &str, run: Option<&str>) -> io::Result<()> {
    let data = json!({"from": from, "to": to, "type": kind});
    log::append(event("task.edge", data, Some(from), run)).map(|_| ())
}

pub fn steer(id: &str, text: &str) -> io::Result<()> {
    log::append(event("task.steer", json!({"id": id, "text": text}), Some(id), None)).map(|_| ())
}

/// Claim `id` for `owner` for `lease_secs`. Refused (`AlreadyExists`) when another owner
/// holds a live lease, checked under the append lock so two writers cannot both win. The
/// same owner renews; a lapsed lease is free; an unknown or terminal task is `NotFound`.
pub fn claim(id: &str, owner: &str, lease_secs: u64) -> io::Result<()> {
    let state = Tasks::load();
    match state.tasks.get(id) {
        None => return Err(io::Error::new(io::ErrorKind::NotFound, format!("no task {id}"))),
        Some(t) if is_terminal(&t.status) => {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("task {id} is {}", t.status)))
        }
        _ => {}
    }
    let (now, id_s, owner_s) = (log::now_millis(), id.to_string(), owner.to_string());
    let free = move |dir: &std::path::Path| {
        let t = Tasks::fold(&log::read_since(dir, 0));
        t.tasks.get(&id_s).is_some_and(|t| {
            !is_terminal(&t.status)
                && (t.owner.as_deref().is_none_or(|o| o == owner_s) || t.lease_until.is_none_or(|l| l <= now))
        })
    };
    let data = json!({"id": id, "owner": owner, "lease_ms": lease_secs * 1000});
    log::append_guarded(event("task.claim", data, Some(id), None).actor_agent(owner), &free)
        .map(|_| ())
        .map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(io::ErrorKind::AlreadyExists, format!("task {id} is held by another owner"))
            } else {
                e
            }
        })
}

/// Claim the open task of foam card `card`, creating it first when none exists (the
/// creation is guarded too, so two writers cannot each make one). Returns the task id.
pub fn claim_card(card: &str, title: &str, github_issue: Option<u64>, owner: &str, lease_secs: u64) -> io::Result<String> {
    let open_for = |t: &Task, card: &str| t.card.as_deref() == Some(card) && !is_terminal(&t.status);
    let find = || Tasks::load().tasks.into_values().find(|t| open_for(t, card)).map(|t| t.id);
    let id = match find() {
        Some(id) => id,
        None => {
            let id = log::new_id();
            let mut data = json!({"id": id, "title": title, "status": "pending", "card": card});
            if let Some(n) = github_issue {
                data["github_issue"] = json!(n);
            }
            let card_s = card.to_string();
            let none_yet = move |dir: &std::path::Path| {
                !Tasks::fold(&log::read_since(dir, 0)).tasks.values().any(|t| open_for(t, &card_s))
            };
            match log::append_guarded(event("task.create", data, Some(&id), None), &none_yet) {
                Ok(_) => id,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => find().ok_or(e)?,
                Err(e) => return Err(e),
            }
        }
    };
    claim(&id, owner, lease_secs)?;
    Ok(id)
}

/// `task plan <graph-plan.json>`: one `task.create` per plan task and one `depends` edge
/// per `deps[]` entry. Returns `(plan key, task id)` in file order. A bad plan (missing
/// key, unknown dep, cycle) writes nothing. With `run`, a retry is idempotent.
pub fn plan(text: &str, run: Option<&str>, repo: Option<&str>) -> io::Result<Vec<(String, String)>> {
    let bad = |m: String| io::Error::new(io::ErrorKind::InvalidInput, m);
    let p: Value = serde_json::from_str(text).map_err(|e| bad(format!("plan is not JSON: {e}")))?;
    let tasks = p["tasks"].as_array().filter(|t| !t.is_empty()).ok_or_else(|| bad("plan needs a non-empty `tasks`".into()))?;
    let mut deps: HashMap<&str, Vec<&str>> = HashMap::new();
    for t in tasks {
        let key = t["id"].as_str().ok_or_else(|| bad("a task has no `id`".into()))?;
        let d: Vec<&str> = t["deps"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if deps.insert(key, d).is_some() {
            return Err(bad(format!("duplicate task id '{key}'")));
        }
    }
    if let Some((k, d)) = deps.iter().find_map(|(k, ds)| ds.iter().find(|d| !deps.contains_key(*d)).map(|d| (k, d))) {
        return Err(bad(format!("task '{k}' depends on unknown '{d}'")));
    }
    // Kahn: a cycle would gate its tasks forever.
    let mut left: HashMap<&str, usize> = deps.iter().map(|(k, d)| (*k, d.len())).collect();
    let mut ready: Vec<&str> = left.iter().filter(|(_, n)| **n == 0).map(|(k, _)| *k).collect();
    let mut seen = 0;
    while let Some(k) = ready.pop() {
        seen += 1;
        for (o, ds) in &deps {
            if ds.contains(&k) {
                let n = left.get_mut(o).expect("every key has a count");
                *n -= 1;
                if *n == 0 {
                    ready.push(o);
                }
            }
        }
    }
    if seen != deps.len() {
        return Err(bad("plan has a dependency cycle".into()));
    }

    let issue = p["issue"].as_u64();
    let before = Tasks::load();
    let mut ids: Vec<(String, String)> = Vec::new();
    for t in tasks {
        let key = t["id"].as_str().unwrap_or_default();
        // A retried plan reuses the tasks its first run created for this run id.
        if let Some(x) = run.and_then(|r| before.tasks.values().find(|x| x.run.as_deref() == Some(r) && x.key.as_deref() == Some(key))) {
            ids.push((key.to_string(), x.id.clone()));
            continue;
        }
        let prompt = t["prompt"].as_str().unwrap_or_default();
        let title = prompt.lines().next().unwrap_or(key).chars().take(80).collect::<String>();
        let mut extra = Map::new();
        extra.insert("key".into(), json!(key));
        for k in ["paths", "tier"] {
            if !t[k].is_null() {
                extra.insert(k.into(), t[k].clone());
            }
        }
        let id = create(NewTask {
            title: if title.is_empty() { key.to_string() } else { title },
            github_issue: issue,
            run: run.map(str::to_string),
            repo: repo.map(str::to_string),
            extra,
            ..NewTask::default()
        })?;
        ids.push((key.to_string(), id));
    }
    let id_of_key: HashMap<&str, &str> = ids.iter().map(|(k, i)| (k.as_str(), i.as_str())).collect();
    for (key, ds) in &deps {
        for d in ds {
            let known = before.edges.iter().any(|e| (e.from.as_str(), e.to.as_str()) == (id_of_key[key], id_of_key[d]));
            if !known {
                edge(id_of_key[key], id_of_key[d], "depends", run)?;
            }
        }
    }
    Ok(ids)
}

/// Ids of tasks whose every blocker is terminal and that nobody holds: what a scheduler
/// would start next.
pub fn frontier(t: &Tasks) -> HashSet<&str> {
    t.tasks
        .values()
        .filter(|x| x.status == "pending" && x.owner.is_none() && !t.is_blocked(&x.id))
        .map(|x| x.id.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::TempHome;

    const PLAN: &str = r#"{"issue": 677, "tasks": [
        {"id": "a", "paths": ["x/"], "prompt": "do a\nmore"},
        {"id": "b", "paths": ["y/"], "prompt": "do b", "deps": ["a"]}]}"#;

    #[test]
    fn plan_yields_tasks_and_edges_and_gates_until_the_blocker_is_terminal() {
        TempHome::with(|_| {
            let ids = plan(PLAN, Some("r-1"), None).unwrap();
            let (a, b) = (&ids[0].1, &ids[1].1);
            let t = Tasks::load();
            assert_eq!((t.tasks.len(), t.edges.len()), (2, 1));
            assert_eq!(t.tasks[a].title, "do a");
            assert_eq!(t.tasks[b].github_issue, Some(677));
            assert_eq!(t.edges[0], Edge { from: b.clone(), to: a.clone(), kind: "depends".into() });
            assert_eq!(t.blockers(b), vec![a.as_str()]);
            assert_eq!(frontier(&t), HashSet::from([a.as_str()]));

            update(a, Map::from_iter([("status".into(), json!("done"))])).unwrap();
            let t = Tasks::load();
            assert!(!t.is_blocked(b));
            assert_eq!(frontier(&t), HashSet::from([b.as_str()]));
            // A retried plan appends nothing and returns the same ids.
            assert_eq!(plan(PLAN, Some("r-1"), None).unwrap(), ids);
            assert_eq!(Tasks::load().tasks.len(), 2);
        });
    }

    #[test]
    fn a_bad_plan_writes_nothing() {
        TempHome::with(|_| {
            let cycle = r#"{"issue":1,"tasks":[{"id":"a","paths":["p"],"prompt":"a","deps":["b"]},{"id":"b","paths":["q"],"prompt":"b","deps":["a"]}]}"#;
            let unknown = r#"{"issue":1,"tasks":[{"id":"a","paths":["p"],"prompt":"a","deps":["zz"]}]}"#;
            assert!(plan(cycle, None, None).is_err());
            assert!(plan(unknown, None, None).is_err());
            assert!(Tasks::load().tasks.is_empty());
        });
    }

    #[test]
    fn blocked_by_is_parsed_once_at_create_into_a_depends_edge() {
        assert_eq!(parse_blocked_by("intro\n- **Blocked by:** #673, #695 (and #673)\nBlocked by: none"), vec!["#673", "#695"]);
        TempHome::with(|_| {
            let blocker = create(NewTask { title: "slice 1".into(), github_issue: Some(673), ..NewTask::default() }).unwrap();
            let task = create(NewTask {
                title: "slice 5".into(),
                github_issue: Some(677),
                body: Some("Blocked by: #673, #999".into()),
                ..NewTask::default()
            })
            .unwrap();
            let t = Tasks::load();
            assert_eq!(t.blockers(&task), vec![blocker.as_str()], "#999 names no task: gates nothing");
            update(&blocker, Map::from_iter([("status".into(), json!("done"))])).unwrap();
            assert!(!Tasks::load().is_blocked(&task));
        });
    }

    #[test]
    fn finishing_a_card_task_lifts_the_gate_and_the_issue_ref_prefers_the_issue_task() {
        TempHome::with(|_| {
            // A plan sub-task also carries the issue: `#677` must still name the card task.
            plan(r#"{"issue": 677, "tasks": [{"id": "a", "paths": ["x/"], "prompt": "sub"}]}"#, None, None).unwrap();
            let card = claim_card("677-x", "Task graph", Some(677), "a-w1", 600).unwrap();
            let waiter = create(NewTask { title: "next".into(), body: Some("Blocked by: #677".into()), ..NewTask::default() }).unwrap();
            let t = Tasks::load();
            assert_eq!(t.blockers(&waiter), vec![card.as_str()]);
            assert_eq!(t.open_for_card("677-x"), Some(card.as_str()));

            update(&card, Map::from_iter([("status".into(), json!("done"))])).unwrap();
            let t = Tasks::load();
            assert!(!t.is_blocked(&waiter));
            assert_eq!(t.open_for_card("677-x"), None);
        });
    }

    #[test]
    fn a_lapsed_lease_no_longer_owns_the_task() {
        TempHome::with(|_| {
            claim_card("677-x", "Task graph", None, "a-w1", 600).unwrap();
            assert!(Tasks::load().owned_by("a-w1").is_some());
            let id = claim_card("677-y", "Other", None, "a-w2", 0).unwrap();
            assert!(Tasks::load().owned_by("a-w2").is_none(), "lease of 0 s is already lapsed: {id}");
        });
    }

    #[test]
    fn claiming_a_card_creates_its_task_once() {
        TempHome::with(|_| {
            let id = claim_card("677-x", "Task graph", Some(677), "a-w1", 600).unwrap();
            assert_eq!(claim_card("677-x", "Task graph", Some(677), "a-w1", 600).unwrap(), id);
            assert_eq!(claim_card("677-x", "Task graph", Some(677), "a-w2", 600).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(Tasks::load().tasks.len(), 1);
        });
    }

    #[test]
    fn a_live_lease_refuses_a_second_owner_and_a_lapsed_one_does_not() {
        TempHome::with(|_| {
            let id = create(NewTask { title: "t".into(), ..NewTask::default() }).unwrap();
            claim(&id, "a-w1", 600).unwrap();
            claim(&id, "a-w1", 600).unwrap();
            assert_eq!(claim(&id, "a-w2", 600).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(Tasks::load().tasks[&id].status, "running");
            let dir = log::log_dir().unwrap();
            // A zero-length lease is already lapsed.
            let ev = event("task.claim", json!({"id": id, "owner": "a-w1", "lease_ms": 0}), Some(&id), None);
            log::append_at(&dir, ev, log::now_millis(), 1 << 20).unwrap();
            claim(&id, "a-w2", 600).unwrap();
            assert_eq!(Tasks::load().tasks[&id].owner.as_deref(), Some("a-w2"));
        });
    }
}

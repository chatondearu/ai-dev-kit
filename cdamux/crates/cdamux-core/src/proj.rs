//! Projections over the event log (ADR-027, ADR-029): `board` (tasks + `board.card`), the
//! run graph the Fleet tab draws (in the shape of the `runs/<id>.json` cache) and `cost`
//! (`usage` events summed per UTC day, agent, task). Folds only: no projection is a store,
//! so deleting `runs/` loses nothing, and the `cost` cache `proj/cost.json` holds its own
//! cursor and is rebuildable: delete `proj/` and the next read folds the log again. It is
//! not `proj/snapshot.json`, whose cursor lets retention drop segments.

use crate::log;
use crate::orch_graph::{OrchGraphEdge, OrchGraphFile, OrchGraphNode};
use crate::task::{is_terminal, Tasks};
use crate::usage::Usage;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// One card of the live board: a foam card, a task, or both (joined on `card`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BoardRow {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub column: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github_issue: Option<u64>,
    pub blocked: bool,
}

/// Column of a task with no `board.card` of its own.
fn column_of(status: &str, blocked: bool) -> &'static str {
    match status {
        _ if blocked => "backlog",
        "pending" => "ready",
        "running" => "in-progress",
        s if is_terminal(s) => "done",
        _ => "in-progress",
    }
}

/// Fold `events` into board rows: the latest `board.card` per card gives the column (git
/// stays the cross-machine truth for cards, ADR-021); a task joins its card by `card`.
pub fn board(events: &[Value]) -> Vec<BoardRow> {
    let tasks = Tasks::fold(events);
    let mut cards: BTreeMap<String, String> = BTreeMap::new();
    for v in events.iter().filter(|v| v["type"] == "board.card") {
        if let (Some(card), Some(col)) = (v["data"]["card"].as_str(), v["data"]["column"].as_str()) {
            cards.insert(card.to_string(), col.to_string());
        }
    }
    let mut rows: Vec<BoardRow> = tasks
        .tasks
        .values()
        .map(|t| {
            let blocked = tasks.is_blocked(&t.id);
            let column = t
                .card
                .as_ref()
                .and_then(|c| cards.remove(c))
                .unwrap_or_else(|| column_of(&t.status, blocked).to_string());
            BoardRow { card: t.card.clone(), task: Some(t.id.clone()), column, github_issue: t.github_issue, blocked }
        })
        .collect();
    rows.extend(cards.into_iter().map(|(card, column)| BoardRow {
        card: Some(card),
        task: None,
        column,
        github_issue: None,
        blocked: false,
    }));
    rows
}

pub fn board_lines(rows: &[BoardRow]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let what = r.card.as_deref().or(r.task.as_deref()).unwrap_or("-");
            let issue = r.github_issue.map_or(String::new(), |n| format!(" · #{n}"));
            format!("{} · {what}{issue}{}", r.column, if r.blocked { " · blocked" } else { "" })
        })
        .collect()
}

/// Run ids that own at least one task.
pub fn run_ids(tasks: &Tasks) -> Vec<String> {
    let mut ids: Vec<String> = tasks.tasks.values().filter_map(|t| t.run.clone()).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The graph of `run_id` as the `runs/<id>.json` shape: a node per task (`phase` and
/// `status` the task status, `message` its title), an edge per task edge between two of
/// its tasks. `None` when the run owns no task.
pub fn graph_for_run(tasks: &Tasks, run_id: &str) -> Option<OrchGraphFile> {
    let mine: Vec<_> = tasks.tasks.values().filter(|t| t.run.as_deref() == Some(run_id)).collect();
    let first = mine.first()?;
    let nodes: Vec<OrchGraphNode> = mine
        .iter()
        .map(|t| OrchGraphNode {
            id: t.id.clone(),
            kind: "task".into(),
            phase: t.status.clone(),
            status: t.status.clone(),
            message: t.title.clone(),
            parent: t.parent.clone(),
        })
        .collect();
    let has = |id: &str| nodes.iter().any(|n| n.id == id);
    let edges = tasks
        .edges
        .iter()
        .filter(|e| has(&e.from) && has(&e.to))
        .map(|e| OrchGraphEdge { from: e.from.clone(), to: e.to.clone(), edge_type: e.kind.clone() })
        .collect();
    let done = mine.iter().all(|t| is_terminal(&t.status));
    Some(OrchGraphFile {
        run_id: run_id.to_string(),
        repo: first.repo.clone().unwrap_or_default(),
        session: None,
        updated_at: String::new(),
        nodes,
        edges,
        status: Some(if done { "done" } else { "running" }.into()),
        ended_at: None,
    })
}

/// [`graph_for_run`] over the log of `$CDAMUX_HOME`.
pub fn load_run_graph(run_id: &str) -> Option<OrchGraphFile> {
    graph_for_run(&Tasks::load(), run_id)
}

/// Write `runs/<id>.json` for every run of the log that has no file yet (the cache is
/// rebuilt, never overwritten: the writer of a file still owns it). Returns the
/// number written.
pub fn rebuild_runs_cache() -> io::Result<usize> {
    let dir = crate::orch_graph::orch_graph_runs_dir(std::path::Path::new(""));
    let tasks = Tasks::load();
    let mut written = 0;
    for id in run_ids(&tasks).iter().filter(|id| crate::state::valid_state_id(id)) {
        let path = dir.join(format!("{id}.json"));
        if path.exists() {
            continue;
        }
        let Some(g) = graph_for_run(&tasks, id) else { continue };
        std::fs::create_dir_all(&dir)?;
        crate::state::write_atomic(&path, serde_json::to_string_pretty(&g)?.as_bytes())?;
        written += 1;
    }
    Ok(written)
}

const NONE: &str = "-";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Reported or estimated amount per unit; a tokens-only event adds none.
    pub amounts: BTreeMap<String, f64>,
    /// Runs that reported neither a token nor an amount.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unreported: u64,
    /// Spawn markers: unknown only until the same agent, role and tier report. Never set
    /// in a [`CostState::group`] result, which counts them in `unreported`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pending: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Totals {
    /// False when no token was reported: the counts are unknown, not zero.
    fn has_tokens(&self) -> bool {
        self.input > 0 || self.cached > 0 || self.output > 0
    }

    fn reported(&self) -> bool {
        self.has_tokens() || !self.amounts.is_empty()
    }

    /// Amounts per unit, never added across units; `None` for tokens only.
    pub fn cost_cell(&self) -> Option<String> {
        let parts: Vec<String> = self.amounts.iter().map(|(u, a)| format!("{a:.4} {u}")).collect();
        (!parts.is_empty()).then(|| parts.join(" + "))
    }

    fn add(&mut self, o: &Totals) {
        self.input += o.input;
        self.cached += o.cached;
        self.output += o.output;
        self.unreported += o.unreported;
        self.pending += o.pending;
        for (u, a) in &o.amounts {
            *self.amounts.entry(u.clone()).or_default() += a;
        }
    }
}

/// One cost cell: the fold key is every field but the totals, so any `--by` and `--since`
/// derives from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostRow {
    pub day: String,
    pub agent: String,
    pub task: String,
    /// Absent from a cache written before #974.
    #[serde(default = "none")]
    pub role: String,
    #[serde(default = "none")]
    pub tier: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CostState {
    pub cursor: u64,
    pub rows: Vec<CostRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Agent,
    Task,
    Day,
    Role,
    Tier,
    /// `role/tier`.
    RoleTier,
}

fn none() -> String {
    NONE.to_string()
}

impl By {
    const ALL: [(&'static str, Self); 6] = [
        ("agent", Self::Agent),
        ("task", Self::Task),
        ("day", Self::Day),
        ("role", Self::Role),
        ("tier", Self::Tier),
        ("role-tier", Self::RoleTier),
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(n, _)| *n == s).map(|(_, b)| *b)
    }

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, b)| *b == self).map_or("", |(n, _)| n)
    }
}

/// `YYYY-MM-DD` (UTC) of a unix-millisecond timestamp (Hinnant's civil-from-days).
pub fn utc_day(ts_ms: u64) -> String {
    let z = (ts_ms / 86_400_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

impl CostState {
    /// Fold events (any order of types; only `usage` counts) and advance the cursor.
    pub fn fold(&mut self, events: &[Value]) {
        let mut cells: BTreeMap<[String; 5], Totals> = std::mem::take(&mut self.rows)
            .into_iter()
            .map(|r| ([r.day, r.agent, r.task, r.role, r.tier], r.totals))
            .collect();
        for ev in events {
            self.cursor = self.cursor.max(ev["seq"].as_u64().unwrap_or(0));
            if ev["type"] != "usage" {
                continue;
            }
            // A payload this version cannot read is ignored, like an unknown type.
            let Ok(u) = serde_json::from_value::<Usage>(ev["data"].clone()) else { continue };
            let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).unwrap_or(NONE).to_string();
            let key = [
                utc_day(ev["ts"].as_u64().unwrap_or(0)),
                text(&ev["actor"]["agent"]),
                text(&ev["task"]),
                text(&ev["data"]["role"]),
                text(&ev["data"]["tier"]),
            ];
            let mut one = Totals { input: u.input, cached: u.cached, output: u.output, ..Default::default() };
            if let (Some(a), false) = (u.amount.filter(|a| *a > 0.0), u.unit == crate::usage::Unit::Tokens) {
                one.amounts.insert(u.unit.as_str().to_string(), a);
            }
            if !one.reported() {
                let spawn = ev["data"]["pending"] == true;
                (one.pending, one.unreported) = (u64::from(spawn), u64::from(!spawn));
            }
            cells.entry(key).or_default().add(&one);
        }
        self.rows = cells
            .into_iter()
            .map(|([day, agent, task, role, tier], totals)| CostRow { day, agent, task, role, tier, totals })
            .collect();
    }

    /// Rows on or after `since` (`YYYY-MM-DD`) summed by `by`, sorted by key.
    pub fn group(&self, since: Option<&str>, by: By) -> Vec<(String, Totals)> {
        let mut out: BTreeMap<String, Totals> = BTreeMap::new();
        // An agent that reported, on any day, clears its spawn marker for that role and tier.
        let who = |r: &CostRow| (r.agent.clone(), r.role.clone(), r.tier.clone());
        let reported: std::collections::BTreeSet<_> = self.rows.iter().filter(|r| r.totals.reported()).map(who).collect();
        for r in self.rows.iter().filter(|r| since.is_none_or(|s| r.day.as_str() >= s)) {
            let mut totals = r.totals.clone();
            let pending = std::mem::take(&mut totals.pending);
            if !reported.contains(&who(r)) {
                totals.unreported += pending;
            } else if totals.unreported == 0 && !totals.reported() {
                continue;
            }
            let key = match by {
                By::Agent => r.agent.clone(),
                By::Task => r.task.clone(),
                By::Day => r.day.clone(),
                By::Role => r.role.clone(),
                By::Tier => r.tier.clone(),
                By::RoleTier => format!("{}/{}", r.role, r.tier),
            };
            out.entry(key).or_default().add(&totals);
        }
        out.into_iter().collect()
    }
}

fn cache_path(home: &Path) -> PathBuf {
    home.join("proj/cost.json")
}

/// Fold what the log gained since the cached cursor and rewrite the cache. A missing,
/// unreadable or ahead-of-the-log cache (deleted `proj/`, reset home) folds from scratch.
/// A cache that cannot be written is not an error: the folded state is still returned.
pub fn refresh_cost(home: &Path) -> CostState {
    let dir = home.join("log");
    let cached = std::fs::read_to_string(cache_path(home))
        .ok()
        .and_then(|t| serde_json::from_str::<CostState>(&t).ok())
        .filter(|s| s.cursor <= log::last_seq(&dir));
    let fresh = cached.is_none();
    let mut state = cached.unwrap_or_default();
    let new = log::read_since(&dir, state.cursor);
    if !new.is_empty() || fresh {
        state.fold(&new);
        let _ = serde_json::to_vec(&state).map(|b| crate::state::write_atomic(&cache_path(home), &b));
    }
    state
}

/// The same fold as [`refresh_cost`], kept in memory by a reader that polls: the first call
/// loads it, later ones fold the appended events only.
#[derive(Debug, Default)]
pub struct CostFeed {
    pub state: CostState,
    tail: Option<log::LogTail>,
}

impl CostFeed {
    /// True when the costs may have changed.
    pub fn tick(&mut self, home: &Path) -> bool {
        let Some(tail) = &mut self.tail else {
            self.state = refresh_cost(home);
            self.tail = Some(log::LogTail::at(self.state.cursor));
            return true;
        };
        let (reset, new) = tail.read(&home.join("log"));
        if reset {
            self.state = CostState::default();
        }
        if !new.is_empty() {
            self.state.fold(&new);
        }
        reset || !new.is_empty()
    }
}

/// One-screen table: key, token counts, amount per unit.
pub fn render(groups: &[(String, Totals)], by: By) -> String {
    let head = by.name();
    let mut out = format!("{head:<24} {:>12} {:>12} {:>12}  cost\n", "input", "cached", "output");
    let mut total = Totals::default();
    let line = |key: &str, t: &Totals| {
        let mut cost = t.cost_cell().unwrap_or_else(none);
        if t.unreported > 0 {
            cost.push_str(&format!(" (+{} unknown)", t.unreported));
        }
        let n = |v: u64| if t.has_tokens() || t.unreported == 0 && !t.reported() { v.to_string() } else { "unknown".into() };
        format!("{key:<24} {:>12} {:>12} {:>12}  {cost}\n", n(t.input), n(t.cached), n(t.output))
    };
    for (k, t) in groups {
        out.push_str(&line(k, t));
        total.add(t);
    }
    out.push_str(&line("total", &total));
    out
}

pub fn rows_json(groups: &[(String, Totals)], by: By) -> io::Result<String> {
    let key = by.name();
    let rows: Vec<Value> = groups
        .iter()
        .map(|(k, t)| {
            let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
            v[key] = k.clone().into();
            if !t.has_tokens() {
                for count in ["input", "cached", "output"] {
                    v[count] = Value::Null;
                }
            }
            v
        })
        .collect();
    serde_json::to_string(&rows).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{append_at, NewEvent};
    use crate::paths::TempHome;
    use crate::task;
    use serde_json::json;

    #[test]
    fn runs_cache_rebuilds_from_the_log_to_the_same_graph_and_keeps_the_old_shape() {
        TempHome::with(|home| {
            let plan = r#"{"issue":7,"tasks":[{"id":"a","paths":["p"],"prompt":"first"},{"id":"b","paths":["q"],"prompt":"second","deps":["a"]}]}"#;
            task::plan(plan, Some("r-abc"), Some("/repo")).unwrap();
            let live = load_run_graph("r-abc").unwrap();
            assert_eq!(rebuild_runs_cache().unwrap(), 1);
            let file = home.join("runs/r-abc.json");
            let cached: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            // Golden of the old `runs/*.json` keys.
            let keys: Vec<&str> = cached.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(keys, ["edges", "ended_at", "nodes", "repo", "run_id", "status", "updated_at"]);
            assert_eq!(cached["nodes"][0].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["id", "kind", "message", "parent", "phase", "status"]);
            assert_eq!(cached["edges"][0]["type"], "depends");
            // Nothing in the cache but the log: delete it, the projection renders the same.
            std::fs::remove_file(&file).unwrap();
            assert_eq!(serde_json::to_value(load_run_graph("r-abc").unwrap()).unwrap(), serde_json::to_value(live).unwrap());
            // An existing file is never overwritten.
            std::fs::write(&file, "{}").unwrap();
            assert_eq!(rebuild_runs_cache().unwrap(), 0);
        });
    }

    #[test]
    fn board_joins_cards_and_tasks_and_blocked_tasks_wait_in_backlog() {
        TempHome::with(|_| {
            let blocker = task::create(task::NewTask { title: "b".into(), github_issue: Some(1), ..Default::default() }).unwrap();
            task::create(task::NewTask {
                title: "t".into(),
                card: Some("677-x".into()),
                body: Some("Blocked by: #1".into()),
                ..Default::default()
            })
            .unwrap();
            let dir = crate::log::log_dir().unwrap();
            let card = |c: &str, col: &str| crate::log::NewEvent::new("board.card", json!({"card": c, "column": col}));
            crate::log::append(card("other", "review")).unwrap();
            let rows = board(&crate::log::read_since(&dir, 0));
            // Task rows come in id order (ULIDs of one millisecond are unordered): sort.
            let mut cols: Vec<(&str, &str)> = rows.iter().map(|r| (r.card.as_deref().unwrap_or("-"), r.column.as_str())).collect();
            cols.sort_unstable();
            assert_eq!(cols, [("-", "ready"), ("677-x", "backlog"), ("other", "review")]);
            task::update(&blocker, serde_json::Map::from_iter([("status".into(), json!("done"))])).unwrap();
            let after = board(&crate::log::read_since(&dir, 0));
            assert_eq!(after.iter().find(|r| r.card.as_deref() == Some("677-x")).unwrap().column, "ready");
        });
    }

    const DAY: u64 = 86_400_000;

    fn d_ms() -> u64 {
        20_806 * DAY
    }

    fn usage(log: &Path, ts: u64, agent: &str, task: Option<&str>, data: Value) {
        let mut ev = NewEvent::new("usage", data).actor_agent(agent);
        ev.task = task.map(str::to_string);
        append_at(log, ev, ts, 8 << 20).unwrap();
    }

    fn fixture(home: &Path) {
        let log = home.join("log");
        // 2026-12-18 = day 20805 of the epoch.
        let d1 = 20_805 * DAY + 1_000;
        let d2 = d1 + DAY;
        let paid = |i, o, a: f64| json!({"input": i, "cached": 0, "output": o, "unit": "usd", "amount": a, "source": "result"});
        usage(&log, d1, "a-w1", Some("t1"), paid(100, 10, 0.5));
        usage(&log, d1, "a-w2", Some("t1"), paid(200, 20, 0.25));
        usage(&log, d2, "a-w1", Some("t2"), paid(300, 30, 1.0));
        usage(&log, d2, "a-w1", None, json!({"input": 7, "cached": 3, "output": 1, "unit": "tokens", "source": "hook"}));
        usage(&log, d2, "a-w2", Some("t2"), json!({"input": 5, "unit": "credits", "amount": 12.0, "source": "result"}));
        append_at(&log, NewEvent::new("msg", json!({})), d2, 8 << 20).unwrap();
    }

    #[test]
    fn fold_gives_cost_by_agent_task_and_day() {
        let tmp = tempfile::tempdir().unwrap();
        fixture(tmp.path());
        let s = refresh_cost(tmp.path());
        let by = |b| s.group(None, b);
        let usd = |t: &Totals| t.amounts.get("usd").copied().unwrap_or(0.0);

        let agents = by(By::Agent);
        assert_eq!(agents.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["a-w1", "a-w2"]);
        assert!((usd(&agents[0].1) - 1.5).abs() < 1e-9);
        assert_eq!((agents[0].1.input, agents[0].1.cached, agents[0].1.output), (407, 3, 41));
        assert_eq!(agents[1].1.amounts["credits"], 12.0);

        let tasks = by(By::Task);
        assert_eq!(tasks.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["-", "t1", "t2"]);
        assert!((usd(&tasks[1].1) - 0.75).abs() < 1e-9);
        assert!(tasks[0].1.amounts.is_empty(), "tokens-only event adds tokens, no amount");

        let days = by(By::Day);
        assert_eq!(days.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["2026-12-18", "2026-12-19"]);
        assert!((usd(&days[0].1) - 0.75).abs() < 1e-9);
        assert!((usd(&days[1].1) - 1.0).abs() < 1e-9);
        let mut s = s;
        let ev = json!({"type": "usage", "seq": 99, "ts": d_ms(), "data": {"input": 9, "unit": "tokens", "source": "result", "role": "reviewer", "tier": "large"}});
        s.fold(&[ev]);
        let roles = s.group(None, By::parse("role-tier").unwrap());
        assert_eq!(roles.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["-/-", "reviewer/large"]);
        assert_eq!(roles[1].1.input, 9);
        assert_eq!(s.group(Some("2026-12-19"), By::Agent).len(), 3);
        assert!(s.group(Some("2026-12-20"), By::Agent).is_empty());
    }

    #[test]
    fn a_run_without_counts_is_unknown_never_zero_until_it_reports() {
        let ev = |seq: u64, agent: &str, data: Value| json!({"type": "usage", "seq": seq, "ts": d_ms(), "actor": {"agent": agent}, "data": data});
        let marker = json!({"unit": "tokens", "source": "result", "role": "worker", "tier": "large", "pending": true});
        let mut run = marker.clone();
        run["pending"] = false.into();
        let mut s = CostState::default();
        s.fold(&[ev(1, "a-w1", marker.clone()), ev(2, "a-w2", marker)]);
        let table = render(&s.group(None, By::Role), By::Role);
        assert!(table.contains("unknown") && table.contains("(+2 unknown)") && !table.contains(" 0 "), "{table}");
        let rows: Value = serde_json::from_str(&rows_json(&s.group(None, By::Role), By::Role).unwrap()).unwrap();
        assert_eq!((rows[0]["input"].clone(), rows[0]["unreported"].as_u64()), (Value::Null, Some(2)));

        s.fold(&[ev(3, "a-w1", json!({"input": 5, "output": 2, "unit": "tokens", "source": "hook", "role": "worker", "tier": "large"}))]);
        let got = &s.group(None, By::Role)[0].1;
        assert_eq!((got.input, got.output, got.unreported), (5, 2, 1));

        // A silent run under an id that reported stays unknown: only a spawn marker clears.
        s.fold(&[ev(4, "a-w1", run)]);
        assert_eq!(s.group(None, By::Role)[0].1.unreported, 2);
    }

    #[test]
    fn deleting_proj_rebuilds_the_same_result_and_an_incremental_fold_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fixture(home);
        let first = refresh_cost(home);
        assert!(cache_path(home).exists());
        assert_eq!(first.cursor, 6);
        // Cache hit with no new event, then one more event folds incrementally.
        usage(&home.join("log"), 20_806 * DAY, "a-w3", Some("t3"), json!({"input": 1, "unit": "usd", "amount": 2.0, "source": "result"}));
        let incremental = refresh_cost(home);
        std::fs::remove_dir_all(home.join("proj")).unwrap();
        let rebuilt = refresh_cost(home);
        assert_eq!(serde_json::to_value(&incremental).unwrap(), serde_json::to_value(&rebuilt).unwrap());
        assert_eq!(rebuilt.cursor, 7);
        // A cache ahead of a reset log is dropped, not trusted.
        std::fs::remove_dir_all(home.join("log")).unwrap();
        assert!(refresh_cost(home).rows.is_empty());
    }

    #[test]
    fn a_polling_feed_gives_the_cost_of_proj_cost() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fixture(home);
        let mut feed = CostFeed::default();
        assert!(feed.tick(home) && !feed.tick(home));
        for i in 0..2 {
            usage(&home.join("log"), 20_806 * DAY + i, "a-w1", None, json!({"input": 1, "unit": "usd", "amount": 2.0, "source": "result"}));
            assert!(feed.tick(home));
        }
        assert_eq!(feed.state.group(None, By::Agent), refresh_cost(home).group(None, By::Agent));
        let agents = feed.state.group(None, By::Agent);
        assert_eq!(agents[0].1.cost_cell().as_deref(), Some("5.5000 usd"));
        assert_eq!(Totals::default().cost_cell(), None, "tokens only: no amount");
    }

    #[test]
    fn utc_day_matches_known_dates() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(951_782_400_000), "2000-02-29");
        assert_eq!(utc_day(20_805 * DAY), "2026-12-18");
    }
}

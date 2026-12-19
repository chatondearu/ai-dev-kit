//! Projections over the task graph (ADR-029): `board` (tasks + `board.card`) and the run
//! graph the Fleet tab draws, in the shape of the `runs/<id>.json` cache. Folds only: no
//! projection is a store, so deleting `runs/` loses nothing.

use crate::orch_graph::{OrchGraphEdge, OrchGraphFile, OrchGraphNode};
use crate::task::{is_terminal, Tasks};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io;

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
/// rebuilt, never overwritten: `orch.sh` still owns the files it wrote). Returns the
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

#[cfg(test)]
mod tests {
    use super::*;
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
}

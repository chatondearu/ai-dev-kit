//! Read-only live Board projection (ADR-021 / PRD-482).
//!
//! Foam git stays SoT. This module never writes `foam/`. The snapshot is computed
//! on read and is not stored under `$CDAMUX_HOME`.

use crate::board_index::{
    foam_board_cards, rfc3339_now, skip_board_project, BoardCard, BoardIndex,
};
use crate::events;
use crate::project_tree::project_for_path;
use crate::state::{state_list, StateKind};
use crate::tmux::list_tmux_sessions;
use crate::Project;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;

pub const BOARD_COLUMNS: [&str; 5] = ["ready", "in-progress", "in-review", "blocked", "done"];
pub const DONE_CAP: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardError {
    BadScope(String),
}

impl fmt::Display for BoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadScope(s) => write!(f, "invalid scope '{s}'"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardScope {
    Global,
    Project(String),
    Orch(String),
    Session(String),
}

impl BoardScope {
    pub fn as_wire(&self) -> String {
        match self {
            Self::Global => "global".into(),
            Self::Project(n) => format!("project:{n}"),
            Self::Orch(n) => format!("orch:{n}"),
            Self::Session(n) => format!("session:{n}"),
        }
    }
}

/// `global`, `project:<name>`, `orch:<id>`, `session:<id>`. Empty id, `/` in the id,
/// or any other shape is an error.
pub fn parse_scope(raw: &str) -> Result<BoardScope, BoardError> {
    if raw == "global" {
        return Ok(BoardScope::Global);
    }
    let Some((kind, id)) = raw.split_once(':') else {
        return Err(BoardError::BadScope(raw.into()));
    };
    if id.is_empty() || id.contains('/') {
        return Err(BoardError::BadScope(raw.into()));
    }
    match kind {
        "project" => Ok(BoardScope::Project(id.into())),
        "orch" => Ok(BoardScope::Orch(id.into())),
        "session" => Ok(BoardScope::Session(id.into())),
        _ => Err(BoardError::BadScope(raw.into())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardLive {
    pub worker: String,
    pub orch: String,
    pub status: String,
    pub session: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardCardView {
    pub id: String,
    pub project: String,
    pub title: String,
    pub foam_status: String,
    pub priority: String,
    pub github_issue: Option<u64>,
    pub pr: Option<u32>,
    pub live: Option<BoardLive>,
    pub column: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardCounts {
    pub ready: usize,
    #[serde(rename = "in-progress")]
    pub in_progress: usize,
    #[serde(rename = "in-review")]
    pub in_review: usize,
    pub blocked: usize,
    pub done: usize,
}

impl BoardCounts {
    fn from_cards(cards: &[BoardCardView]) -> Self {
        let mut c = Self {
            ready: 0,
            in_progress: 0,
            in_review: 0,
            blocked: 0,
            done: 0,
        };
        for card in cards {
            match card.column.as_str() {
                "ready" => c.ready += 1,
                "in-progress" => c.in_progress += 1,
                "in-review" => c.in_review += 1,
                "blocked" => c.blocked += 1,
                "done" => c.done += 1,
                _ => {}
            }
        }
        c
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSnapshot {
    pub v: u64,
    pub generated_at: String,
    pub scope: String,
    pub columns: Vec<String>,
    pub cards: Vec<BoardCardView>,
    pub counts: BoardCounts,
}

/// One foam card as the projection sees it (no filesystem path).
#[derive(Debug, Clone)]
pub struct FoamInput {
    pub project: String,
    pub slug: String,
    pub title: String,
    pub foam_status: String,
    pub priority: String,
    pub github_issue: Option<u64>,
    pub updated: String,
}

/// Reader-computed agent row. `attach` is false for `dormant` (no overlay).
#[derive(Debug, Clone)]
pub struct AgentInput {
    pub id: String,
    pub project: String,
    pub issue: Option<u64>,
    pub pr: Option<u32>,
    pub status: String,
    pub orch: String,
    pub session: String,
    pub attach: bool,
}

fn column_rank(col: &str) -> u8 {
    match col {
        "ready" => 0,
        "in-progress" => 1,
        "in-review" => 2,
        "blocked" => 3,
        "done" => 4,
        _ => 5,
    }
}

fn live_rank(status: &str) -> u8 {
    match status {
        "blocked" => 0,
        "working" => 1,
        "idle" => 2,
        _ => 3,
    }
}

/// PRD `columnOf`. `live_status` is the reader-computed status of the winning
/// attached agent, or `None` when nobody attaches (including dormant).
pub fn column_of(foam_status: &str, live_status: Option<&str>) -> Option<&'static str> {
    if live_status == Some("blocked") {
        return Some("blocked");
    }
    if foam_status == "done" {
        return Some("done");
    }
    if matches!(live_status, Some("working") | Some("idle")) {
        return Some(if foam_status == "in-review" {
            "in-review"
        } else {
            "in-progress"
        });
    }
    match foam_status {
        "in-review" => Some("in-review"),
        "in-progress" => Some("in-progress"),
        "ready" => Some("ready"),
        _ => None,
    }
}

fn pick_agent<'a>(agents: &'a [AgentInput], project: &str, issue: Option<u64>) -> Option<&'a AgentInput> {
    let issue = issue?;
    let mut hits: Vec<&AgentInput> = agents
        .iter()
        .filter(|a| a.attach && a.project == project && a.issue == Some(issue))
        .collect();
    hits.sort_by(|a, b| {
        live_rank(&a.status)
            .cmp(&live_rank(&b.status))
            .then_with(|| a.id.cmp(&b.id))
    });
    hits.into_iter().next()
}

fn apply_scope<'a>(cards: &'a [BoardCardView], scope: &BoardScope) -> Vec<&'a BoardCardView> {
    cards
        .iter()
        .filter(|c| match scope {
            BoardScope::Global => true,
            BoardScope::Project(n) => c.project == *n,
            BoardScope::Orch(id) => c.live.as_ref().is_some_and(|l| l.orch == *id),
            BoardScope::Session(id) => c.live.as_ref().is_some_and(|l| l.session == *id),
        })
        .collect()
}

fn cap_done(cards: Vec<BoardCardView>, updated: &HashMap<String, String>) -> Vec<BoardCardView> {
    let mut done_idx: Vec<usize> = cards
        .iter()
        .enumerate()
        .filter(|(_, c)| c.column == "done")
        .map(|(i, _)| i)
        .collect();
    done_idx.sort_by(|a, b| {
        let ua = updated.get(&cards[*a].id).map(String::as_str).unwrap_or("");
        let ub = updated.get(&cards[*b].id).map(String::as_str).unwrap_or("");
        ub.cmp(ua)
            .then_with(|| cards[*a].id.cmp(&cards[*b].id))
    });
    if done_idx.len() <= DONE_CAP {
        return cards;
    }
    let drop: std::collections::HashSet<usize> = done_idx.into_iter().skip(DONE_CAP).collect();
    cards
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !drop.contains(i))
        .map(|(_, c)| c)
        .collect()
}

/// Pure snapshot: foam cards + reader-computed agents + scope + Done cap.
pub fn project_snapshot(
    foam: &[FoamInput],
    agents: &[AgentInput],
    scope: &BoardScope,
    generated_at: &str,
) -> BoardSnapshot {
    let mut updated = HashMap::new();
    let mut cards: Vec<BoardCardView> = Vec::new();
    for f in foam {
        let winner = pick_agent(agents, &f.project, f.github_issue);
        let live_status = winner.map(|w| w.status.as_str());
        let Some(column) = column_of(&f.foam_status, live_status) else {
            continue;
        };
        let id = format!("{}:{}", f.project, f.slug);
        updated.insert(id.clone(), f.updated.clone());
        let live = winner.map(|w| BoardLive {
            worker: w.id.clone(),
            orch: w.orch.clone(),
            status: w.status.clone(),
            session: w.session.clone(),
        });
        cards.push(BoardCardView {
            id,
            project: f.project.clone(),
            title: f.title.clone(),
            foam_status: f.foam_status.clone(),
            priority: f.priority.clone(),
            github_issue: f.github_issue,
            pr: winner.and_then(|w| w.pr),
            live,
            column: column.to_string(),
        });
    }
    let scoped: Vec<BoardCardView> = apply_scope(&cards, scope).into_iter().cloned().collect();
    let mut cards = cap_done(scoped, &updated);
    cards.sort_by(|a, b| {
        column_rank(&a.column)
            .cmp(&column_rank(&b.column))
            .then_with(|| {
                if a.column == "done" {
                    let ua = updated.get(&a.id).map(String::as_str).unwrap_or("");
                    let ub = updated.get(&b.id).map(String::as_str).unwrap_or("");
                    ub.cmp(ua).then_with(|| a.id.cmp(&b.id))
                } else {
                    a.id.cmp(&b.id)
                }
            })
    });
    let counts = BoardCounts::from_cards(&cards);
    BoardSnapshot {
        v: 1,
        generated_at: generated_at.to_string(),
        scope: scope.as_wire(),
        columns: BOARD_COLUMNS.iter().map(|s| (*s).to_string()).collect(),
        cards,
        counts,
    }
}

fn foam_inputs(projects: &[Project]) -> Vec<FoamInput> {
    let mut out = Vec::new();
    for p in projects {
        if skip_board_project(&p.name, &p.path) {
            continue;
        }
        for c in foam_board_cards(&p.path) {
            out.push(foam_to_input(&p.name, c));
        }
    }
    out
}

fn foam_to_input(project: &str, c: BoardCard) -> FoamInput {
    FoamInput {
        project: project.to_string(),
        slug: c.slug,
        title: c.title,
        foam_status: c.status,
        priority: c.priority,
        github_issue: c.github_issue,
        updated: c.updated,
    }
}

fn reader_status(stored: Option<&str>, host: &str, live: &std::collections::HashSet<String>) -> String {
    if host.is_empty() || !live.contains(host) {
        "dormant".into()
    } else {
        stored.unwrap_or("").to_string()
    }
}

fn agent_from_record(
    id: &str,
    v: &Value,
    projects: &[Project],
    live: &std::collections::HashSet<String>,
    session_path: &HashMap<String, String>,
) -> Option<AgentInput> {
    let host = v.get("host").and_then(Value::as_str).unwrap_or("");
    let status = reader_status(v.get("status").and_then(Value::as_str), host, live);
    let path = v
        .get("repo")
        .and_then(Value::as_str)
        .or_else(|| v.get("cwd").and_then(Value::as_str))
        .or_else(|| session_path.get(host).map(String::as_str))?;
    let project = project_for_path(path, projects)?.name.clone();
    let issue = v
        .get("issue")
        .and_then(|i| i.get("number"))
        .and_then(Value::as_u64);
    let pr = v
        .get("pr")
        .and_then(|p| p.get("number"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let role = v.get("role").and_then(Value::as_str);
    let parent = v
        .get("parent")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let orch = if role == Some("orchestrator") {
        id.to_string()
    } else {
        parent.unwrap_or(id).to_string()
    };
    Some(AgentInput {
        id: id.to_string(),
        project,
        issue,
        pr,
        attach: status != "dormant",
        status,
        orch,
        session: host.to_string(),
    })
}

fn load_agents(projects: &[Project]) -> Vec<AgentInput> {
    let sessions = list_tmux_sessions().unwrap_or_default();
    let live: std::collections::HashSet<String> = sessions.iter().map(|s| s.name.clone()).collect();
    let session_path: HashMap<String, String> =
        sessions.into_iter().map(|s| (s.name, s.path)).collect();
    state_list(StateKind::Agents)
        .into_iter()
        .filter_map(|(id, _, v)| agent_from_record(&id, &v, projects, &live, &session_path))
        .collect()
}

/// Live snapshot for discovered projects (no git fetch).
pub fn snapshot_for_projects(projects: &[Project], scope: &str) -> Result<BoardSnapshot, BoardError> {
    let scope = parse_scope(scope)?;
    Ok(project_snapshot(
        &foam_inputs(projects),
        &load_agents(projects),
        &scope,
        &rfc3339_now(),
    ))
}

fn card_sig(c: &BoardCardView) -> (String, String, Option<String>, String) {
    (
        c.foam_status.clone(),
        c.live.as_ref().map(|l| l.status.clone()).unwrap_or_default(),
        c.live.as_ref().map(|l| l.worker.clone()),
        c.column.clone(),
    )
}

/// Emit `board.card` for cards whose foam status, attached live status, or column changed.
pub fn emit_board_diffs(before: &BoardSnapshot, after: &BoardSnapshot) {
    let old: HashMap<&str, &BoardCardView> = before.cards.iter().map(|c| (c.id.as_str(), c)).collect();
    for c in &after.cards {
        let changed = match old.get(c.id.as_str()) {
            None => true,
            Some(prev) => card_sig(prev) != card_sig(c),
        };
        if changed {
            let live = serde_json::to_value(&c.live).unwrap_or(Value::Null);
            events::emit_board_card(&c.id, &c.column, &c.foam_status, &live, c.pr);
        }
    }
}

fn index_foam_status(index: &BoardIndex) -> HashMap<(String, String), String> {
    let mut m = HashMap::new();
    for p in &index.projects {
        for list in [&p.ready, &p.in_progress, &p.in_review, &p.blocked_by] {
            for c in list {
                m.insert((p.name.clone(), c.slug.clone()), c.status.clone());
            }
        }
    }
    m
}

fn card_slug(id: &str) -> &str {
    id.split_once(':').map(|(_, s)| s).unwrap_or(id)
}

/// On `cdamux board refresh`: emit `board.card` when foam status changed vs the previous index.
/// No previous index (first refresh) emits nothing.
pub fn emit_refresh_foam_changes(prev: Option<&BoardIndex>, after: &BoardSnapshot) {
    let Some(prev) = prev else {
        return;
    };
    let old = index_foam_status(prev);
    for c in &after.cards {
        let prev_status = old.get(&(c.project.clone(), card_slug(&c.id).to_string()));
        let changed = match prev_status.map(String::as_str) {
            Some(prev) => prev != c.foam_status.as_str(),
            // Resume index has no done/backlog lists; absence there is not a change.
            None => matches!(
                c.foam_status.as_str(),
                "ready" | "in-progress" | "in-review"
            ),
        };
        if changed {
            let live = serde_json::to_value(&c.live).unwrap_or(Value::Null);
            events::emit_board_card(&c.id, &c.column, &c.foam_status, &live, c.pr);
        }
    }
}

/// Fail-open: after an agent status write, emit `board.card` when the projection moved.
pub fn emit_on_agent_status(id: &str, prev_stored: Option<&str>, record: &Value) {
    let issue = record
        .get("issue")
        .and_then(|i| i.get("number"))
        .and_then(Value::as_u64);
    if issue.is_none() {
        return;
    }
    let Ok(cfg) = crate::load_config() else {
        return;
    };
    let projects = crate::discover_projects(&cfg.projects);
    if projects.is_empty() {
        return;
    }
    let foam = foam_inputs(&projects);
    let mut after_agents = load_agents(&projects);
    let after = project_snapshot(&foam, &after_agents, &BoardScope::Global, "x");
    if let Some(a) = after_agents.iter_mut().find(|a| a.id == id) {
        let host = record.get("host").and_then(Value::as_str).unwrap_or("");
        let sessions = list_tmux_sessions().unwrap_or_default();
        let live: std::collections::HashSet<String> =
            sessions.iter().map(|s| s.name.clone()).collect();
        a.status = reader_status(prev_stored, host, &live);
        a.attach = a.status != "dormant";
    }
    let before = project_snapshot(&foam, &after_agents, &BoardScope::Global, "x");
    emit_board_diffs(&before, &after);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn foam(
        project: &str,
        slug: &str,
        status: &str,
        issue: Option<u64>,
        updated: &str,
    ) -> FoamInput {
        FoamInput {
            project: project.into(),
            slug: slug.into(),
            title: slug.into(),
            foam_status: status.into(),
            priority: "P1".into(),
            github_issue: issue,
            updated: updated.into(),
        }
    }

    fn agent(
        id: &str,
        project: &str,
        issue: u64,
        status: &str,
        attach: bool,
        orch: &str,
        session: &str,
    ) -> AgentInput {
        AgentInput {
            id: id.into(),
            project: project.into(),
            issue: Some(issue),
            pr: None,
            status: status.into(),
            orch: orch.into(),
            session: session.into(),
            attach,
        }
    }

    fn snap(foam: &[FoamInput], agents: &[AgentInput], scope: &str) -> BoardSnapshot {
        project_snapshot(foam, agents, &parse_scope(scope).unwrap(), "2026-12-06T00:00:00Z")
    }

    fn col<'a>(s: &'a BoardSnapshot, id: &str) -> Option<&'a str> {
        s.cards.iter().find(|c| c.id == id).map(|c| c.column.as_str())
    }

    fn live_status<'a>(s: &'a BoardSnapshot, id: &str) -> Option<&'a str> {
        s.cards
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.live.as_ref().map(|l| l.status.as_str()))
    }

    #[test]
    fn column_of_table() {
        assert_eq!(column_of("done", Some("blocked")), Some("blocked"));
        assert_eq!(column_of("ready", Some("working")), Some("in-progress"));
        assert_eq!(column_of("backlog", Some("working")), Some("in-progress"));
        assert_eq!(column_of("ready", Some("idle")), Some("in-progress"));
        assert_eq!(column_of("in-review", Some("working")), Some("in-review"));
        assert_eq!(column_of("ready", Some("needs_input")), Some("ready"));
        assert_eq!(column_of("in-progress", Some("error")), Some("in-progress"));
        assert_eq!(column_of("ready", Some("done")), Some("ready"));
        assert_eq!(column_of("backlog", None), None);
        assert_eq!(column_of("ready", None), Some("ready"));
        assert_eq!(column_of("in-progress", None), Some("in-progress"));
        assert_eq!(column_of("in-review", None), Some("in-review"));
        assert_eq!(column_of("done", None), Some("done"));
    }

    #[test]
    fn blocked_beats_foam_done() {
        let s = snap(
            &[foam("kit", "x", "done", Some(1), "2026-12-01")],
            &[agent("a-b", "kit", 1, "blocked", true, "a-o", "c-w")],
            "global",
        );
        assert_eq!(col(&s, "kit:x"), Some("blocked"));
        assert_eq!(live_status(&s, "kit:x"), Some("blocked"));
    }

    #[test]
    fn working_pulls_ready_and_backlog() {
        let s = snap(
            &[
                foam("kit", "r", "ready", Some(1), "2026-12-01"),
                foam("kit", "b", "backlog", Some(2), "2026-12-01"),
            ],
            &[
                agent("a-1", "kit", 1, "working", true, "a-o", "c-1"),
                agent("a-2", "kit", 2, "idle", true, "a-o", "c-2"),
            ],
            "global",
        );
        assert_eq!(col(&s, "kit:r"), Some("in-progress"));
        assert_eq!(col(&s, "kit:b"), Some("in-progress"));
        let ready = s.cards.iter().find(|c| c.id == "kit:r").unwrap();
        assert_eq!(ready.foam_status, "ready");
        assert_eq!(ready.column, "in-progress");
    }

    #[test]
    fn working_leaves_in_review() {
        let s = snap(
            &[foam("kit", "r", "in-review", Some(1), "2026-12-01")],
            &[agent("a-1", "kit", 1, "working", true, "a-o", "c-1")],
            "global",
        );
        assert_eq!(col(&s, "kit:r"), Some("in-review"));
        assert_eq!(live_status(&s, "kit:r"), Some("working"));
    }

    #[test]
    fn needs_input_does_not_pull() {
        let s = snap(
            &[foam("kit", "r", "ready", Some(1), "2026-12-01")],
            &[agent("a-1", "kit", 1, "needs_input", true, "a-o", "c-1")],
            "global",
        );
        assert_eq!(col(&s, "kit:r"), Some("ready"));
        assert_eq!(live_status(&s, "kit:r"), Some("needs_input"));
    }

    #[test]
    fn backlog_without_live_is_omitted() {
        let s = snap(
            &[foam("kit", "b", "backlog", Some(1), "2026-12-01")],
            &[],
            "global",
        );
        assert!(s.cards.is_empty());
        assert_eq!(s.counts.ready, 0);
    }

    #[test]
    fn dormant_working_on_ready_does_not_pull_or_attach() {
        let s = snap(
            &[foam("kit", "r", "ready", Some(1), "2026-12-01")],
            &[agent("a-1", "kit", 1, "dormant", false, "a-o", "c-dead")],
            "global",
        );
        assert_eq!(col(&s, "kit:r"), Some("ready"));
        assert_eq!(live_status(&s, "kit:r"), None);
        assert!(s.cards[0].live.is_none());
    }

    #[test]
    fn blocked_beats_working_on_join() {
        let s = snap(
            &[foam("kit", "r", "ready", Some(1), "2026-12-01")],
            &[
                agent("a-z", "kit", 1, "working", true, "a-o", "c-1"),
                agent("a-a", "kit", 1, "blocked", true, "a-o", "c-2"),
            ],
            "global",
        );
        assert_eq!(col(&s, "kit:r"), Some("blocked"));
        assert_eq!(s.cards[0].live.as_ref().unwrap().worker, "a-a");
    }

    #[test]
    fn agent_without_card_creates_none() {
        let s = snap(
            &[foam("kit", "r", "ready", Some(1), "2026-12-01")],
            &[agent("a-1", "kit", 99, "working", true, "a-o", "c-1")],
            "global",
        );
        assert_eq!(col(&s, "kit:r"), Some("ready"));
        assert!(s.cards[0].live.is_none());
        assert_eq!(s.cards.len(), 1);
    }

    #[test]
    fn scope_filters_and_rejects() {
        let cards = [foam("kit", "r", "ready", Some(1), "2026-12-01")];
        let agents = [agent("a-1", "kit", 1, "working", true, "a-o", "c-w")];
        assert_eq!(snap(&cards, &agents, "project:kit").cards.len(), 1);
        assert!(snap(&cards, &agents, "project:other").cards.is_empty());
        assert_eq!(snap(&cards, &agents, "orch:a-o").cards.len(), 1);
        assert!(snap(&cards, &agents, "orch:a-x").cards.is_empty());
        assert_eq!(snap(&cards, &agents, "session:c-w").cards.len(), 1);
        let ready_only = snap(
            &[foam("kit", "z", "ready", None, "2026-12-01")],
            &[],
            "orch:a-o",
        );
        assert!(ready_only.cards.is_empty(), "no live → excluded from orch scope");
        for bad in ["", "foo", "project:", "project:a/b", "orch:", "session:x/y", "GLOBAL"] {
            assert!(parse_scope(bad).is_err(), "{bad}");
        }
        assert!(parse_scope("global").is_ok());
    }

    #[test]
    fn done_cap_keeps_newest_20() {
        let cards: Vec<FoamInput> = (0..21)
            .map(|i| {
                foam(
                    "kit",
                    &format!("d{i:02}"),
                    "done",
                    None,
                    &format!("2026-12-{:02}", i + 1),
                )
            })
            .collect();
        // d00 updated 2026-12-01 … d20 updated 2026-12-21; newest 20 drop d00.
        let s = snap(&cards, &[], "global");
        assert_eq!(s.counts.done, 20);
        assert_eq!(s.cards.len(), 20);
        assert!(s.cards.iter().all(|c| c.id != "kit:d00"));
        assert!(s.cards.iter().any(|c| c.id == "kit:d20"));
        assert_eq!(s.cards[0].id, "kit:d20");
    }

    #[test]
    fn snapshot_shape_has_no_paths() {
        let s = snap(
            &[foam("kit", "r", "ready", Some(1), "2026-12-01")],
            &[agent("a-1", "kit", 1, "working", true, "a-o", "c-w")],
            "global",
        );
        let raw = serde_json::to_string(&s).unwrap();
        assert!(raw.contains("\"v\":1"));
        assert!(raw.contains("\"generated_at\""));
        assert!(raw.contains("\"scope\":\"global\""));
        assert!(raw.contains("kit:r"));
        assert!(!raw.contains('/'), "{raw}");
        assert_eq!(s.columns, BOARD_COLUMNS);
    }

    fn write_card(dir: &std::path::Path, name: &str, body: &str) {
        std::fs::create_dir_all(dir.join("foam/board")).unwrap();
        std::fs::write(dir.join("foam/board").join(name), body).unwrap();
    }

    #[test]
    fn io_dormant_host_does_not_pull() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", tmp.path());
        let repo = tmp.path().join("kit");
        write_card(
            &repo,
            "1-ready.md",
            "---\nstatus: ready\npriority: P1\nupdated: 2026-12-01\ntitle: ready\ngithub_issue: 1\n---\n",
        );
        crate::state::state_set(
            crate::state::StateKind::Agents,
            "a-w",
            &json!({
                "id": "a-w", "role": "worker", "parent": "a-o",
                "host": "c-dead", "status": "working",
                "repo": repo.display().to_string(),
                "issue": {"number": 1},
            }),
        )
        .unwrap();
        let projects = [Project {
            name: "kit".into(),
            path: repo,
            root_label: "t".into(),
        }];
        let s = snapshot_for_projects(&projects, "global").unwrap();
        assert_eq!(s.cards.len(), 1);
        assert_eq!(s.cards[0].column, "ready");
        assert!(s.cards[0].live.is_none(), "dormant must not attach");
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn emit_diffs_only_when_column_or_live_changes() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", tmp.path());
        let foam = [foam("kit", "r", "ready", Some(1), "2026-12-01")];
        let a = [agent("a-1", "kit", 1, "working", true, "a-o", "c-1")];
        let before = snap(&foam, &[], "global");
        let after = snap(&foam, &a, "global");
        emit_board_diffs(&before, &after);
        emit_board_diffs(&after, &after);
        let items = crate::events::read_events(0).unwrap();
        let cards: Vec<_> = items.iter().filter(|v| v["type"] == "board.card").collect();
        assert_eq!(cards.len(), 1, "{items:?}");
        assert_eq!(cards[0]["card"], "kit:r");
        assert_eq!(cards[0]["column"], "in-progress");
        assert_eq!(cards[0]["v"], 1);
        assert!(cards[0]["ts"].as_u64().is_some());
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn emit_refresh_skips_unindexed_done() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", tmp.path());
        let prev = BoardIndex {
            generated_at: "x".into(),
            projects: vec![crate::board_index::BoardProject {
                name: "kit".into(),
                path: "kit".into(),
                ready: vec![crate::board_index::BoardCard {
                    slug: "r".into(),
                    title: "r".into(),
                    status: "ready".into(),
                    priority: "P1".into(),
                    github_issue: None,
                    blocked_by: vec![],
                    updated: "2026-12-01".into(),
                }],
                in_progress: vec![],
                in_review: vec![],
                blocked_by: vec![],
                open_prs: vec![],
                drift: vec![],
                skip: None,
                error: None,
            }],
        };
        let after = snap(
            &[
                foam("kit", "r", "ready", None, "2026-12-01"),
                foam("kit", "d", "done", None, "2026-12-02"),
            ],
            &[],
            "global",
        );
        emit_refresh_foam_changes(Some(&prev), &after);
        let items = crate::events::read_events(0).unwrap();
        assert!(
            items.iter().all(|v| v["type"] != "board.card"),
            "{items:?}"
        );
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn emit_refresh_on_tracked_status_change() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", tmp.path());
        let prev = BoardIndex {
            generated_at: "x".into(),
            projects: vec![crate::board_index::BoardProject {
                name: "kit".into(),
                path: "kit".into(),
                ready: vec![crate::board_index::BoardCard {
                    slug: "r".into(),
                    title: "r".into(),
                    status: "ready".into(),
                    priority: "P1".into(),
                    github_issue: None,
                    blocked_by: vec![],
                    updated: "2026-12-01".into(),
                }],
                in_progress: vec![],
                in_review: vec![],
                blocked_by: vec![],
                open_prs: vec![],
                drift: vec![],
                skip: None,
                error: None,
            }],
        };
        let after = snap(
            &[foam("kit", "r", "in-progress", None, "2026-12-01")],
            &[],
            "global",
        );
        emit_refresh_foam_changes(Some(&prev), &after);
        let items = crate::events::read_events(0).unwrap();
        let cards: Vec<_> = items.iter().filter(|v| v["type"] == "board.card").collect();
        assert_eq!(cards.len(), 1, "{items:?}");
        assert_eq!(cards[0]["card"], "kit:r");
        assert_eq!(cards[0]["foam_status"], "in-progress");
        std::env::remove_var("CDAMUX_HOME");
    }

    #[test]
    fn emit_board_scope_writes_null_card() {
        let _g = crate::paths::env_lock();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("CDAMUX_HOME", tmp.path());
        crate::events::emit_board_scope("project:kit");
        let items = crate::events::read_events(0).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["type"], "board.scope");
        assert_eq!(items[0]["card"], Value::Null);
        assert_eq!(items[0]["scope"], "project:kit");
        assert_eq!(items[0]["v"], 1);
        std::env::remove_var("CDAMUX_HOME");
    }
}

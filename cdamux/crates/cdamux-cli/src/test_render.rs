//! Shared render harness for TUI tests: draw into a `TestBackend`, return text lines,
//! compare against golden snapshots in `tests/snapshots/`.
//!
//! Snapshots capture text only (no colors) and are fully deterministic: fixed
//! fixtures, no clock, no tmux, no filesystem lookups.
//! Rewrite them with `CDAMUX_UPDATE_SNAPSHOTS=1 cargo test`.

use crate::app_tabs::AppTab;
use crate::theme;
use crate::fleet_draw::{draw_app_screen, draw_rename_modal, DrawState, FocusArea, RenameState, SideTab};
use crate::fleet_tree::{flatten_tree, TreeRow};
use crate::refresh::{Marks, RepoRuns, StatusCache};
use crate::graph_view::GraphScene;
use cdamux_core::focus_graph::FocusGraph;
use cdamux_core::global_graph::{GlobalQuery, GraphFilter};
use crate::settings_form::SettingsForm;
use crate::spawn_modal::{draw_modal, ModalState};
use cdamux_core::{
    session_registry::SessionRecord, AgentLinks, ChildKind, LinkRef, ChildRow, Config, EnrichedSession, GroupBy,
    CheckState, PendingAsk,
    OrchGraphFile, OrchGraphRunSummary, OrchRunStatusFile, OrchWorkerStatus, PaneLayout,
    PreviewSource, Project, ProjectRoot, ProjectSessionTree, ProjectTreeNode, SessionChrome,
    SessionState,
};
use ratatui::{backend::TestBackend, Frame, Terminal};
use std::path::PathBuf;

pub(crate) const SIZES: [(u16, u16); 3] = [(80, 24), (120, 40), (200, 50)];

pub(crate) fn buffer_lines(term: &Terminal<TestBackend>) -> Vec<String> {
    let buf = term.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

/// Draw one frame at `w`x`h` and return the screen as text rows.
pub(crate) fn render(w: u16, h: u16, draw: impl FnOnce(&mut Frame)) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(draw).unwrap();
    buffer_lines(&term)
}

/// Compare `lines` with `tests/snapshots/<name>.txt` (rewrite when `CDAMUX_UPDATE_SNAPSHOTS` is set).
pub(crate) fn assert_snapshot(name: &str, lines: &[String]) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(format!("{name}.txt"));
    // Trailing blanks are noise in diffs.
    let actual: String = lines.iter().map(|l| format!("{}\n", l.trim_end())).collect();
    if std::env::var_os("CDAMUX_UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("missing snapshot {}; run CDAMUX_UPDATE_SNAPSHOTS=1 cargo test", path.display())
    });
    assert!(
        expected == actual,
        "snapshot {name} changed ({}); rerun with CDAMUX_UPDATE_SNAPSHOTS=1 to accept\n--- expected\n{expected}--- actual\n{actual}",
        path.display()
    );
}

fn session(name: &str, path: &str, state: SessionState, agent: &str, issue: Option<u32>) -> EnrichedSession {
    EnrichedSession {
        name: name.into(),
        path: path.into(),
        group_key: String::new(),
        state,
        agent: agent.into(),
        issue,
        ..Default::default()
    }
}

fn row(session: EnrichedSession, depth: usize, expanded: Option<bool>) -> TreeRow {
    TreeRow::Session { session, depth, expanded }
}

fn worker(id: &str, phase: &str, message: &str) -> TreeRow {
    TreeRow::Child {
        row: ChildRow::from_orch_worker(
            &OrchWorkerStatus {
                id: id.into(),
                phase: phase.into(),
                message: message.into(),
                ..Default::default()
            },
            false,
        ),
        depth: 1,
        project_path: "/src/alpha".into(),
        run: None,
    }
}

pub(crate) fn fixture_rows() -> Vec<TreeRow> {
    vec![
        TreeRow::Project {
            key: "alpha".into(),
            name: "alpha".into(),
            path: "/src/alpha".into(),
            session_count: 2,
            worker_count: 2,
            expanded: true,
        },
        row(session("alpha-main", "/src/alpha", SessionState::Working, "claude", None), 1, None),
        row(session("alpha-42", "/src/alpha", SessionState::NeedsInput, "cursor", Some(42)), 1, None),
        worker("7", "running", "implementing parser"),
        worker("8", "blocked", "waiting on review"),
        TreeRow::Project {
            key: "beta".into(),
            name: "beta".into(),
            path: "/src/beta".into(),
            session_count: 0,
            worker_count: 0,
            expanded: false,
        },
        TreeRow::UnassignedHeader,
        row(session("scratch", "/tmp/scratch", SessionState::Idle, "shell", None), 1, None),
    ]
}

/// A session with a PR and an issue, one with only a branch issue, and a worker with a PR.
pub(crate) fn fixture_link_rows() -> Vec<TreeRow> {
    let link = |number, url: &str, state: Option<&str>, title: Option<&str>| LinkRef {
        number,
        url: Some(url.into()),
        state: state.map(Into::into),
        title: title.map(Into::into),
        checks: None,
        checked_at: None,
    };
    let mut with_pr = session("alpha-312", "/src/alpha", SessionState::Working, "claude", Some(312));
    with_pr.links = AgentLinks {
        pr: Some(link(318, "https://github.com/o/r/pull/318", Some("OPEN"), Some("feat(cdamux): show links"))),
        issue: Some(link(312, "https://github.com/o/r/issues/312", None, None)),
        account: None,
    };
    let mut worker_row = worker("320", "running", "implementing");
    if let TreeRow::Child { row, .. } = &mut worker_row {
        row.links.pr = Some(link(321, "https://github.com/o/r/pull/321", Some("MERGED"), None));
    }
    vec![
        TreeRow::Project {
            key: "alpha".into(),
            name: "alpha".into(),
            path: "/src/alpha".into(),
            session_count: 2,
            worker_count: 1,
            expanded: true,
        },
        row(with_pr, 1, None),
        row(session("alpha-9", "/src/alpha", SessionState::Idle, "cursor", Some(9)), 1, None),
        worker_row,
    ]
}

/// One parent session with a forked child and grandchild, plus a collapsed parent
/// (its hidden child still counts in the project total).
pub(crate) fn fixture_nested_rows() -> Vec<TreeRow> {
    vec![
        TreeRow::Project {
            key: "alpha".into(),
            name: "alpha".into(),
            path: "/src/alpha".into(),
            session_count: 5,
            worker_count: 0,
            expanded: true,
        },
        row(session("alpha-main", "/src/alpha", SessionState::Working, "claude", None), 1, Some(true)),
        row(session("alpha-fork", "/src/alpha", SessionState::NeedsInput, "claude", Some(42)), 2, Some(true)),
        row(session("alpha-fork-2", "/src/alpha", SessionState::Idle, "cursor", None), 3, None),
        row(session("alpha-side", "/src/alpha", SessionState::Done, "claude", None), 1, Some(false)),
    ]
}

/// A session with a running and a stopped CLI sub-agent, plus an orch worker running
/// in a live tmux session (`ORCH_TMUX=1`).
pub(crate) fn fixture_children_rows() -> Vec<TreeRow> {
    let subagent = |id: &str, label: &str, state| TreeRow::Child {
        row: ChildRow {
            id: id.into(),
            label: label.into(),
            kind: ChildKind::Subagent,
            state,
            preview: PreviewSource::None,
            agent_id: None,
            unread: 0,
            pending_ask: false,
            ask: None,
            links: Default::default(),
        },
        depth: 2,
        project_path: "/src/alpha".into(),
        run: None,
    };
    vec![
        TreeRow::Project {
            key: "alpha".into(),
            name: "alpha".into(),
            path: "/src/alpha".into(),
            session_count: 1,
            worker_count: 1,
            expanded: true,
        },
        TreeRow::Child {
            row: ChildRow::from_orch_worker(
                &OrchWorkerStatus {
                    id: "9".into(),
                    phase: "agent".into(),
                    message: "iter 1/10".into(),
                    tmux_session: Some("orch-run1-9".into()),
                    log: Some("/src/alpha/.orch/run/9.log".into()),
                    ..Default::default()
                },
                true,
            ),
            depth: 1,
            project_path: "/src/alpha".into(),
            run: None,
        },
        row(session("alpha-main", "/src/alpha", SessionState::Working, "claude", None), 1, Some(true)),
        subagent("a1b2c3d4e5f6", "Explore", SessionState::Working),
        subagent("f6e5d4c3b2a1", "cda-review", SessionState::Done),
    ]
}

/// Run ids of [`fixture_runs`]: bash harness timestamps and a graph-node.sh `-<pid>` id.
pub(crate) const RUN_MAIN: &str = "20261103T100000Z";
pub(crate) const RUN_42: &str = "cursor-fallback-20261103T110000Z-4242";
pub(crate) const RUN_HEADLESS: &str = "20261103T090000Z";

/// Two sessions each owning a live run, one headless run (the watcher), and Agents
/// workers of `alpha-main`'s run, one of them in a worker tmux session tagged with that run.
pub(crate) fn fixture_runs() -> (ProjectSessionTree, StatusCache) {
    let s = |name: &str, state, agent: &str, parent: Option<&str>, run: Option<&str>| EnrichedSession {
        parent: parent.map(Into::into),
        run: run.map(Into::into),
        ..session(name, "/src/alpha", state, agent, None)
    };
    let worker_session = format!("orch-{RUN_MAIN}-7");
    let tree = ProjectSessionTree {
            global: vec![],
        nodes: vec![ProjectTreeNode {
            project: Project { name: "alpha".into(), path: "/src/alpha".into(), root_label: "src".into() },
            sessions: vec![
                s("alpha-42", SessionState::NeedsInput, "cursor", None, Some(RUN_42)),
                s("alpha-main", SessionState::Working, "claude", None, Some(RUN_MAIN)),
                s(&worker_session, SessionState::Working, "claude", Some("alpha-main"), Some(RUN_MAIN)),
            ],
        }],
        unassigned: vec![],
    };
    let run = |id: &str, session: Option<&str>| OrchGraphRunSummary {
        run_id: id.into(),
        path: format!("/tmp/cdamux-home/runs/{id}.json").into(),
        status: Some("running".into()),
        session: session.map(Into::into),
        live: true,
    };
    let worker = |id: &str, phase: &str, message: &str, tmux: Option<String>| OrchWorkerStatus {
        id: id.into(),
        phase: phase.into(),
        message: message.into(),
        tmux_session: tmux,
        ..Default::default()
    };
    let mut status = StatusCache::new(std::time::Duration::ZERO);
    status.insert_fixture(
        std::path::Path::new("/src/alpha"),
        OrchRunStatusFile {
            run_id: Some(RUN_MAIN.into()),
            workers: vec![
                worker("7", "agent", "iter 1/10", Some(worker_session)),
                worker("8", "blocked", "waiting on review", None),
            ],
            ..Default::default()
        },
        RepoRuns {
            live: vec![run(RUN_42, Some("alpha-42")), run(RUN_MAIN, Some("alpha-main")), run(RUN_HEADLESS, None)],
            recent: vec![],
        },
    );
    (tree, status)
}

pub(crate) fn fixture_runs_rows() -> Vec<TreeRow> {
    let (tree, status) = fixture_runs();
    let open = ["/src/alpha".to_string()].into_iter().collect();
    flatten_tree(&tree, &open, GroupBy::Project, false, &status)
}

/// Restore record fixture (ADR-009).
pub(crate) fn record(name: &str, cwd: &str, agent: &str) -> SessionRecord {
    SessionRecord {
        name: name.into(),
        cwd: cwd.into(),
        agent: agent.into(),
        agent_session_id: None,
        cdamux_id: None,
        parent: None,
        role: "agent".into(),
        layout: PaneLayout::Single,
        created_ts: 1,
        updated_ts: 1,
    }
}

/// One live session and its record, a dormant record under the same project, one
/// with no project (unassigned) and a home-session record (never shown).
pub(crate) fn fixture_dormant() -> (ProjectSessionTree, StatusCache) {
    let tree = ProjectSessionTree {
            global: vec![],
        nodes: vec![ProjectTreeNode {
            project: Project { name: "alpha".into(), path: "/src/alpha".into(), root_label: "src".into() },
            sessions: vec![session("alpha-main", "/src/alpha", SessionState::Working, "claude", None)],
        }],
        unassigned: vec![],
    };
    let mut status = StatusCache::new(std::time::Duration::ZERO);
    status.insert_records(vec![
        record("alpha-main", "/src/alpha", "claude"),
        record("alpha-old", "/src/alpha/api", "cursor"),
        record("cdamux", "/src/alpha", "claude"),
        record("scratch-old", "/tmp/scratch", "claude"),
    ]);
    (tree, status)
}

pub(crate) fn fixture_dormant_rows() -> Vec<TreeRow> {
    let (tree, status) = fixture_dormant();
    let open = ["/src/alpha".to_string()].into_iter().collect();
    flatten_tree(&tree, &open, GroupBy::Project, false, &status)
}

/// The scene of a run file, rooted on its node `root`.
fn run_scene(graph: OrchGraphFile, root: &str) -> GraphScene {
    let run = graph.run_id.clone();
    let graph = FocusGraph::build(&Default::default(), &[], &[graph]);
    let at = graph.nodes.iter().position(|n| n.id == format!("{run}/{root}")).unwrap();
    GraphScene::new(&graph, at)
}

pub(crate) fn fixture_graph() -> GraphScene {
    let graph: OrchGraphFile = serde_json::from_str(
        r#"{"run_id":"run-001","repo":"/src/alpha","updated_at":"2026-01-01T00:00:00Z",
        "status":"running",
        "nodes":[
          {"id":"w1","kind":"worker","phase":"implement","status":"done","message":"ok"},
          {"id":"w2","kind":"worker","phase":"implement","status":"running","message":"writing the parser tests"},
          {"id":"integrator","kind":"integrator","phase":"synthesize","status":"pending","message":"waits for workers"}],
        "edges":[{"from":"w1","to":"integrator","type":"feeds"},{"from":"w2","to":"integrator","type":"feeds"}]}"#,
    )
    .unwrap();
    run_scene(graph, "integrator")
}

/// Graph with a `worker-7` node tied to a CDAMUX_HOME Agents worker, for the step bar.
/// The worker is blocked so no step is still running: durations never read the clock.
pub(crate) fn fixture_steps_graph() -> GraphScene {
    let graph: OrchGraphFile = serde_json::from_str(
        r#"{"run_id":"run-002","repo":"/src/alpha","updated_at":"2026-01-01T00:00:00Z",
        "status":"running",
        "nodes":[
          {"id":"worker-7","kind":"worker","phase":"ci","status":"blocked","message":"CI red on lint"},
          {"id":"worker-7-grounding","kind":"verifier","phase":"grounding","status":"done","message":"ok","parent":"worker-7"}],
        "edges":[]}"#,
    )
    .unwrap();
    let worker = serde_json::from_str(
        r#"{"id":"7","phase":"blocked","message":"CI red on lint","updated_at":"t","phases":[
          {"phase":"agent","started_at":100},{"phase":"verify","started_at":220},
          {"phase":"ci","started_at":230},{"phase":"blocked","started_at":290}]}"#,
    )
    .unwrap();
    GraphScene { workers: vec![worker], workers_run: Some("run-002".into()), ..run_scene(graph, "worker-7") }
}

/// Three projects: dependencies inside and across them, an ask, a finished group.
pub(crate) fn fixture_global() -> GraphScene {
    let task = |id: &str, repo: &str, title: &str, status: &str| {
        serde_json::json!({"type": "task.create", "ts": 0, "repo": repo,
            "data": {"id": id, "title": title, "status": status}})
    };
    let waits = |from: &str, to: &str| serde_json::json!({"type": "task.edge", "data": {"from": from, "to": to}});
    let log = [
        task("a1", "/src/kit", "event log v2", "done"),
        task("a2", "/src/kit", "task graph", "running"),
        task("a3", "/src/kit", "run core loop", "pending"),
        task("b1", "/src/mind", "board api", "running"),
        task("b2", "/src/mind", "review board api", "pending"),
        task("c1", "/src/old", "parser", "done"),
        task("c2", "/src/old", "release", "done"),
        waits("a2", "a1"),
        waits("a3", "a2"),
        waits("b2", "b1"),
        waits("a3", "b1"),
        waits("c2", "c1"),
    ];
    let agents = [serde_json::json!({"id": "a-9", "status": "needs_input", "repo": "/src/mind", "name": "console tile"})];
    let graph = FocusGraph::build(&cdamux_core::task::Tasks::fold(&log), &agents, &[]);
    let gone = Default::default();
    let query = GlobalQuery { now_ms: 0, done_hours: 6, gone: &gone, filter: GraphFilter::All };
    let global = graph.global(&query, |n| n.repo.clone().unwrap_or_default());
    GraphScene::global(&graph, global, GraphFilter::All, Some("a2"))
}

const PREVIEW: &str = "$ cargo test\n   Compiling alpha v0.1.0\nrunning 3 tests\ntest parse ... ok\ntest render ... ok\ntest send ... ok\nwarning: unused import `std::collections::HashMap` in src/parser.rs, remove it or prefix with an underscore to silence this lint\ntest result: ok. 3 passed";

/// Full-screen render of `tab` (Fleet side panel = `side_tab`) with the fixed fixtures.
pub(crate) fn render_app(w: u16, h: u16, tab: AppTab, side_tab: SideTab) -> Vec<String> {
    render_app_ex(w, h, tab, side_tab, fixture_rows(), fixture_graph(), None, false)
}

/// [`render_app`] with `rows`, `graph`, the full-screen Graph view open on node
/// `graph_view`, and the `?` overlay on top when `help`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_app_ex(
    w: u16,
    h: u16,
    tab: AppTab,
    side_tab: SideTab,
    rows: Vec<TreeRow>,
    graph: GraphScene,
    graph_view: Option<usize>,
    help: bool,
) -> Vec<String> {
    render_app_cfg(Config::default(), w, h, tab, side_tab, rows, graph, graph_view, help, Marks::default())
}

/// Stuck badge on the newer asker, cost on both rows with an agent, today's total.
fn fixture_marks() -> Marks {
    let mut marks = Marks { today: Some("3.5000 usd".into()), ..Marks::default() };
    marks.stuck.insert("a-8".into(), "15m".into());
    marks.cost.insert("a-8".into(), "0.4200 usd".into());
    marks.cost.insert("a-7".into(), "1.2000 usd + 3.0000 credits".into());
    marks
}

#[allow(clippy::too_many_arguments)]
fn render_app_cfg(
    mut cfg: Config,
    w: u16,
    h: u16,
    tab: AppTab,
    side_tab: SideTab,
    rows: Vec<TreeRow>,
    graph: GraphScene,
    graph_view: Option<usize>,
    help: bool,
    marks: Marks,
) -> Vec<String> {
    let chrome = SessionChrome {
        repo: "alpha".into(),
        worktree: "main".into(),
        branch: "main".into(),
        agent: "claude".into(),
        uptime: "12m".into(),
        context: "40%".into(),
        tasks: "2/5".into(),
        issue: None,
        cwd: "/src/alpha".into(),
    };
    cfg.projects.roots.push(ProjectRoot { path: "/src".into(), label: "src".into() });
    let settings = SettingsForm::new(None);
    // The chrome links follow the selected row, as in the live TUI.
    let links = match rows.get(1) {
        Some(TreeRow::Session { session, .. }) => session.links.clone(),
        _ => AgentLinks::default(),
    };
    let mut summary = crate::fleet_tree::fleet_summary(&rows);
    if let Some(today) = &marks.today {
        summary = format!("{summary} · today {today}");
    }
    let state = DrawState {
        summary: &summary,
        marks: &marks,
        rows: &rows,
        selected_row: 1,
        side_tab,
        focus: FocusArea::Tree,
        preview_text: PREVIEW,
        preview_scroll: 0,
        links: &links,
        graph: Some(&graph),
        graph_view,
        composer_line: "",
        composer_session: Some("alpha-main"),
        composer_answer: false,
        session_chrome: Some(&chrome),
        status_line: "",
    };
    let (mut tree_rect, mut preview_rect, mut tabs_rect) = (None, None, None);
    render(w, h, |f| {
        draw_app_screen(
            f,
            tab,
            state,
            &cfg,
            &settings,
            "/cfg/cdamux.toml",
            cfg.sessions.group_by,
            false,
            help,
            &mut tree_rect,
            &mut preview_rect,
            &mut tabs_rect,
        )
    })
}

pub(crate) fn render_spawn_modal(w: u16, h: u16) -> Vec<String> {
    let paths = ["/src/alpha", "/src/beta", "/src/gamma"].map(PathBuf::from).to_vec();
    let mut state = ModalState::fixture(paths, vec!["claude".into(), "cursor".into()]);
    render(w, h, |f| draw_modal(f, &mut state))
}

fn rename_fixture() -> RenameState {
    RenameState { old_name: "alpha-main".into(), input: "alpha-api".into() }
}

#[test]
fn short_terminals_keep_tabs_composer_and_modal_hints() {
    // 99x14: stacked sidecar is too short for the chrome box; tabs and the input row stay.
    let screen = render_app(99, 14, AppTab::Fleet, SideTab::Preview).join("\n");
    assert!(screen.contains("Preview · Graph") &&screen.contains("→ alpha-main"), "{screen}");
    assert!(!screen.contains("┌ session"), "{screen}");
    let modal = render(80, 8, |f| draw_rename_modal(f, &rename_fixture())).join("\n");
    assert!(modal.contains("Enter save · Esc cancel"), "{modal}");
}

#[test]
fn top_row_is_two_tabs_and_legend() {
    let fleet = render_app(120, 40, AppTab::Fleet, SideTab::Preview);
    assert!(fleet[0].starts_with("[ 1 Fleet ] [ 2 Settings ]   ○ idle ● working"), "{}", fleet[0]);
    assert!(!fleet.join("\n").contains("cdamux — fleet"));
    let settings = render_app(120, 40, AppTab::Settings, SideTab::Preview);
    assert_eq!(settings[0].trim_end(), "[ 1 Fleet ] [ 2 Settings ]");
}

#[test]
fn preview_chrome_shows_pr_state_title_and_issue() {
    let chrome = |w, h| {
        render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_link_rows(), fixture_graph(), None, false)
            .join("\n")
    };
    for (w, h) in SIZES {
        let screen = chrome(w, h);
        assert!(screen.contains("PR #318 OPEN · issue #312"), "{w}x{h}\n{screen}");
        assert!(screen.contains("feat(cdamux): show links"), "{w}x{h}\n{screen}");
    }
    // Both labels on that line are clickable.
    crate::link_ui::take_recorded();
    let screen = chrome(120, 40);
    let line = screen.lines().position(|l| l.contains("PR #318 OPEN")).expect("link line") as u16;
    let on_line: Vec<String> = crate::link_ui::take_recorded()
        .into_iter()
        .filter_map(|(y, url)| (y == line).then_some(url))
        .collect();
    // The tree column shares screen rows with the side panel and is drawn first.
    let expected = ["https://github.com/o/r/pull/318", "https://github.com/o/r/issues/312"].map(String::from);
    assert!(on_line.ends_with(&expected), "{on_line:?}");
    // A short side pane gives up preview rows before the links.
    let short = chrome(120, 15);
    assert!(short.contains("PR #318 OPEN"), "{short}");
}

#[test]
fn form_controls_render_input_bg_select_checkbox_and_active_tab() {
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let chrome = SessionChrome {
        repo: "alpha".into(),
        worktree: "main".into(),
        branch: "main".into(),
        agent: "claude".into(),
        uptime: "12m".into(),
        context: "40%".into(),
        tasks: "2/5".into(),
        issue: None,
        cwd: "/src/alpha".into(),
    };
    let mut cfg = Config::default();
    cfg.daemon.listen_tailnet = true;
    cfg.projects.roots.push(ProjectRoot { path: "/src".into(), label: "src".into() });
    let settings = SettingsForm::new(None);
    let rows = fixture_rows();
    let graph = fixture_graph();
    let no_links = AgentLinks::default();
    let marks = Marks::default();
    let state = DrawState {
        summary: "",
        marks: &marks,
        rows: &rows,
        selected_row: 1,
        side_tab: SideTab::Preview,
        focus: FocusArea::Tree,
        preview_text: PREVIEW,
        preview_scroll: 0,
        links: &no_links,
        graph: Some(&graph),
        graph_view: None,
        composer_line: "",
        composer_session: Some("alpha-main"),
        composer_answer: false,
        session_chrome: Some(&chrome),
        status_line: "",
    };
    let (mut tree_rect, mut preview_rect, mut tabs_rect) = (None, None, None);
    term.draw(|f| {
        draw_app_screen(
            f,
            AppTab::Settings,
            state,
            &cfg,
            &settings,
            "/cfg/cdamux.toml",
            cfg.sessions.group_by,
            false,
            false,
            &mut tree_rect,
            &mut preview_rect,
            &mut tabs_rect,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let lines: Vec<String> = (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect();
    let screen = lines.join("\n");
    assert!(screen.contains('▾'), "Enum select chrome missing:\n{screen}");
    assert!(screen.contains("[x]"), "bool checkbox missing:\n{screen}");
    // Active Settings tab chip uses accent fill.
    assert_eq!(buf[(12, 0)].bg, theme::accent(), "active tab fill");
    // Scalar input bg on preview_max_lines value.
    let y = lines.iter().position(|l| l.contains("preview_max_lines")).expect("scalar row") as u16;
    let x = (lines[y as usize].find("= ").unwrap() + 2) as u16;
    assert_eq!(buf[(x, y)].bg, theme::input_bg(), "text field input bg");
}

#[test]
fn fleet_rows_show_the_account_only_when_recorded() {
    let line = |row: &TreeRow| {
        let item = crate::fleet_draw::tree_row_item(row);
        render(80, 1, |f| f.render_widget(ratatui::widgets::List::new([item]), f.area())).join("")
    };
    let mut s = session("alpha-1", "/src/alpha", SessionState::Working, "claude", None);
    assert!(line(&row(s.clone(), 1, None)).contains("claude  "), "no account, no suffix");
    s.links.account = Some("perso".into());
    assert!(line(&row(s, 1, None)).contains("claude@perso"));
}

#[test]
fn wrapped_preview_keeps_the_newest_line_visible() {
    for (w, h) in SIZES {
        let screen = render_app(w, h, AppTab::Fleet, SideTab::Preview).join("\n");
        assert!(screen.contains("test result: ok. 3 passed"), "{w}x{h}\n{screen}");
    }
}

/// `ascii_icons`: no status or node glyph outside ASCII in Fleet and graph screens.
#[test]
fn ascii_icons_screens_hold_no_unicode_glyph() {
    cdamux_core::set_ascii_icons(true);
    let screens = || {
        let mut cfg = Config::default();
        cfg.ui.ascii_icons = true;
        let app = |rows, graph, view| {
            render_app_cfg(cfg.clone(), 80, 24, AppTab::Fleet, SideTab::Graph, rows, graph, view, false, fixture_marks())
        };
        // Tall enough for the root row (`label > path`). Its footer keeps the key-name arrows.
        let mut settings = render_app_cfg(
            cfg.clone(), 120, 40, AppTab::Settings, SideTab::Preview, fixture_rows(), fixture_graph(), None, false,
            Marks::default(),
        );
        settings.retain(|l| !l.contains("j/k move"));
        assert!(settings.iter().any(|l| l.contains("root = src > /src")), "{settings:#?}");
        [
            app(fixture_rows(), fixture_graph(), None),
            app(fixture_nested_rows(), fixture_graph(), None),
            app(fixture_children_rows(), fixture_graph(), None),
            app(fixture_dormant_rows(), fixture_graph(), None),
            app(fixture_link_rows(), fixture_graph(), None),
            app(fixture_ask_rows(), fixture_graph(), None),
            app(fixture_rows(), fixture_graph(), Some(1)),
            app(fixture_rows(), fixture_steps_graph(), Some(0)),
            settings,
        ]
        .concat()
        .join("\n")
    };
    let screen = screens();
    cdamux_core::set_ascii_icons(false);
    // `█` is also the scrollbar thumb, `└` a border corner and `·` also separates text: the
    // queued node and the nested row are checked in place instead.
    for unicode in cdamux_core::Glyph::ALL.map(|g| g.forms().0) {
        if !['█', '└', '·'].contains(&unicode) {
            assert!(!screen.contains(unicode), "{unicode}\n{screen}");
        }
    }
    assert!(screen.contains("┃. waits for"), "{screen}");
    assert!(screen.contains("` v ! alpha-fork"), "{screen}");
}

/// Two workers that asked (the newer one listed first) and a session with a red PR.
pub(crate) fn fixture_ask_rows() -> Vec<TreeRow> {
    let asking = |id: &str, age_secs| {
        let mut w = worker(id, "blocked", "needs a decision");
        if let TreeRow::Child { row, .. } = &mut w {
            row.agent_id = Some(format!("a-{id}"));
            row.pending_ask = true;
            row.ask = Some(PendingAsk { id: format!("m-{id}"), kind: "ask".into(), text: "which db?".into(), age_secs });
        }
        w
    };
    let mut s = session("alpha-main", "/src/alpha", SessionState::Working, "claude", None);
    s.links.pr = Some(LinkRef {
        number: 712,
        url: None,
        state: Some("OPEN".into()),
        title: None,
        checks: Some(CheckState::Red),
        checked_at: None,
    });
    vec![
        TreeRow::Project {
            key: "alpha".into(),
            name: "alpha".into(),
            path: "/src/alpha".into(),
            session_count: 1,
            worker_count: 2,
            expanded: true,
        },
        asking("8", 30),
        asking("7", 240),
        row(s, 1, None),
    ]
}

/// `w`: the oldest ask first, inside a project and between projects, folds ignored.
#[test]
fn waiting_view_lists_asks_oldest_first_through_folds() {
    let asking = |name: &str, age_secs, parent: Option<&str>| {
        let mut s = session(name, "/src/x", SessionState::Blocked, "claude", None);
        s.parent = parent.map(Into::into);
        s.pending_ask = true;
        s.ask = Some(PendingAsk { id: format!("m-{name}"), kind: "ask".into(), text: String::new(), age_secs });
        s
    };
    let node = |name: &str, sessions| ProjectTreeNode {
        project: Project { name: name.into(), path: format!("/src/{name}").into(), root_label: "src".into() },
        sessions,
    };
    let tree = ProjectSessionTree {
        global: vec![],
        nodes: vec![
            node("alpha", vec![asking("a-new", 10, None)]),
            node(
                "beta",
                vec![
                    session("b-parent", "/src/beta", SessionState::NeedsInput, "claude", None),
                    asking("b-mid", 60, None),
                    asking("b-old", 600, Some("b-parent")),
                ],
            ),
        ],
        unassigned: vec![],
    };
    // Both projects folded, and the parent of the oldest ask too.
    let folded = [crate::fleet_tree::session_fold_key("b-parent")].into_iter().collect();
    let status = StatusCache::new(std::time::Duration::ZERO);
    let names: Vec<String> = flatten_tree(&tree, &folded, GroupBy::Project, true, &status)
        .iter()
        .map(|r| match r {
            TreeRow::Project { name, .. } => format!("[{name}]"),
            TreeRow::Session { session, .. } => session.name.clone(),
            _ => "?".into(),
        })
        .collect();
    assert_eq!(names, ["[beta]", "b-old", "b-mid", "b-parent", "[alpha]", "a-new"]);
}

#[test]
fn ask_badge_is_never_cut() {
    for (w, h) in SIZES {
        let rows = fixture_ask_rows();
        let screen = render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, rows, fixture_graph(), None, false).join("\n");
        assert!(screen.contains("◆ ask 4m") && screen.contains("PR#712 ✗"), "{w}x{h}\n{screen}");
        assert!(screen.contains("2 asks · 1 PR (1✗)"), "{w}x{h}\n{screen}");
    }
    // A name longer than the row is cut instead of the badge.
    let mut long = session(&"x".repeat(90), "/src/alpha", SessionState::Blocked, "claude", None);
    long.pending_ask = true;
    long.ask = Some(PendingAsk { id: "m-1".into(), kind: "ask".into(), text: String::new(), age_secs: 7200 });
    let screen = render_app_ex(80, 24, AppTab::Fleet, SideTab::Preview, vec![row(long, 1, None)], fixture_graph(), None, false);
    assert!(screen.iter().any(|l| l.contains("x…") && l.contains("◆ ask 2h")), "{screen:#?}");
}

#[test]
fn events_overlay_keeps_the_newest_and_says_when_there_are_none() {
    use crate::fleet_draw::{draw_events_overlay, EventsView};
    use cdamux_core::event_tail::EventLine;
    let lines = (0..20).map(|i| EventLine { ts: i * 1000, text: format!("event-{i:02}") }).collect();
    let mut view = EventsView { title: "alpha".into(), lines };
    let screen = render(60, 8, |f| draw_events_overlay(f, f.area(), &view, 60_000)).join("\n");
    assert!(screen.contains("41s  event-19") && !screen.contains("event-13"), "{screen}");
    view.lines.clear();
    let empty = render(60, 8, |f| draw_events_overlay(f, f.area(), &view, 0)).join("\n");
    assert!(empty.contains("(no events)"), "{empty}");
}

#[test]
fn golden_screens() {
    for (w, h) in SIZES {
        let screens = [
            ("fleet", render_app(w, h, AppTab::Fleet, SideTab::Preview)),
            ("fleet-graph", render_app(w, h, AppTab::Fleet, SideTab::Graph)),
            ("graph-view", render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_rows(), fixture_graph(), Some(1), false)),
            ("graph-global", render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_rows(), fixture_global(), Some(1), false)),
            (
                "graph-steps",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_rows(), fixture_steps_graph(), Some(0), false),
            ),
            (
                "fleet-nested",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_nested_rows(), fixture_graph(), None, false),
            ),
            (
                "fleet-runs",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_runs_rows(), fixture_graph(), None, false),
            ),
            (
                "fleet-children",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_children_rows(), fixture_graph(), None, false),
            ),
            (
                "fleet-dormant",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_dormant_rows(), fixture_graph(), None, false),
            ),
            ("spawn-modal", render_spawn_modal(w, h)),
            ("rename-modal", render(w, h, |f| draw_rename_modal(f, &rename_fixture()))),
            ("settings", render_app(w, h, AppTab::Settings, SideTab::Preview)),
            (
                "fleet-links",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_link_rows(), fixture_graph(), None, false),
            ),
            // The new badges and marks on one screen.
            (
                "fleet-asks",
                render_app_cfg(Config::default(), w, h, AppTab::Fleet, SideTab::Preview, fixture_ask_rows(), fixture_graph(), None, false, fixture_marks()),
            ),
            (
                "help",
                render_app_ex(w, h, AppTab::Fleet, SideTab::Preview, fixture_rows(), fixture_graph(), None, true),
            ),
        ];
        for (name, lines) in screens {
            assert_snapshot(&format!("{name}-{w}x{h}"), &lines);
        }
    }
}

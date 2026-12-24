//! `cdamux nav` (#337): Fleet tree in a dedicated `cdamux-nav` session.
//!
//! Opening the navigator never splits or join-panes into agent sessions; Enter and
//! `q` use `switch-client` only. Alt-N (example bind) toggles via `toggle_nav_client`.
//! From [`WIDE_FROM`] columns the graph of the selected row sits right of the tree (#1013).

use crate::dismiss::{dismiss_child, DismissOutcome};
use crate::fleet_draw::{draw_help_overlay, draw_tree_column, row_index_from_mouse, tree_list_inner};
use crate::fleet_tree::{
    child_at_row, default_expanded, flatten_tree, focus_session_in_tree, graph_target_at_row,
    move_selection, orch_repo_at_row, reanchor_selection, session_at_row, set_row_fold,
    toggle_row_fold, dormant_at_row, TreeRow,
};
use crate::graph_view::{card_at, draw_graph_panel, GraphPane, GraphScene};
use crate::keymap::{fit_footer, map_key_event, DashboardAction};
use crate::refresh::{Interval, StatusCache};
use crate::tui::{agent_at_row, TerminalGuard};
use cdamux_core::{
    build_project_session_tree_ex, default_client, ensure_nav_session, kill_permanent,
    leave_nav_to_session, list_tmux_sessions_strict, load_config, nav_return_or_home, toggle_nav_client,
    ProjectSessionTree, NAV_SESSION_NAME,
};
use crossterm::event::{self, Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::Line,
    widgets::Paragraph,
    Frame,
};
use std::collections::HashSet;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// Primary binds per PRD-334.
const FOOTER: &str = "j/k · ⏎ · d · x · ? · q";
const WIDE_FOOTER: &str = "j/k · ⏎ · d · x · v view · p pin · ? · q";
/// Columns from which the graph is shown, and the width the tree then keeps.
const WIDE_FROM: u16 = 160;
const WIDE_TREE_COLS: u16 = 38;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivateKind {
    Attach,
    DormantHint,
    ToggleFold,
}

fn activate_kind(rows: &[TreeRow], idx: usize) -> ActivateKind {
    if session_at_row(rows, idx).is_some() {
        ActivateKind::Attach
    } else if dormant_at_row(rows, idx).is_some() {
        ActivateKind::DormantHint
    } else {
        ActivateKind::ToggleFold
    }
}

struct NavAreas {
    tree: Rect,
    /// Only from [`WIDE_FROM`] columns.
    graph: Option<Rect>,
    footer: Rect,
}

fn nav_layout(area: Rect) -> NavAreas {
    let [body, footer] = Layout::vertical([Constraint::Min(3), Constraint::Length(2)]).areas(area);
    if area.width < WIDE_FROM {
        return NavAreas { tree: body, graph: None, footer };
    }
    let [tree, graph] = Layout::horizontal([Constraint::Length(WIDE_TREE_COLS), Constraint::Min(1)]).areas(body);
    NavAreas { tree, graph: Some(graph), footer }
}

fn tree_row_at(
    term: Rect,
    column: u16,
    row: u16,
    row_count: usize,
    selected_row: usize,
) -> Option<usize> {
    let inner = tree_list_inner(nav_layout(term).tree, false);
    row_index_from_mouse(inner, column, row, row_count, selected_row)
}

/// Position in the scene of the card under the mouse.
fn graph_card_at(term: Rect, column: u16, row: u16, scene: Option<&GraphScene>, card: Option<&str>) -> Option<usize> {
    let (area, scene) = (nav_layout(term).graph?, scene?);
    card_at(scene, card_position(scene, card), area, column, row)
}

/// The clicked card, while the scene still holds it.
fn card_position(scene: &GraphScene, card: Option<&str>) -> Option<usize> {
    scene.nodes.iter().position(|n| Some(n.id.as_str()) == card)
}

/// Load or refresh the graph of the selected row; reads nothing below [`WIDE_FROM`].
#[allow(clippy::too_many_arguments)]
fn sync_graph(
    graph: &mut GraphPane,
    term: Rect,
    due: bool,
    rows: &[TreeRow],
    selected_row: usize,
    tree: &ProjectSessionTree,
    status: &StatusCache,
) -> bool {
    if nav_layout(term).graph.is_none() {
        return false;
    }
    let target = graph_target_at_row(rows, selected_row, tree, status);
    graph.row_repo = orch_repo_at_row(rows, selected_row).unwrap_or_default();
    graph.marks.clone_from(&status.marks);
    graph.update(true, due, &target, agent_at_row(rows, selected_row).as_deref())
}

struct NavView<'a> {
    rows: &'a [TreeRow],
    selected_row: usize,
    hovered_row: Option<usize>,
    status_line: &'a str,
    show_help: bool,
    scene: Option<&'a GraphScene>,
    /// Id of the clicked card.
    card: Option<&'a str>,
}

fn draw_nav(f: &mut Frame, view: NavView) {
    let areas = nav_layout(f.area());
    // No badges in the navigator's tree: they are Fleet's.
    draw_tree_column(f, areas.tree, view.rows, view.selected_row, view.hovered_row, false, &Default::default());
    if let Some(area) = areas.graph {
        let cursor = view.scene.and_then(|s| card_position(s, view.card));
        draw_graph_panel(f, area, view.scene, cursor);
    }
    let keys = if areas.graph.is_some() { WIDE_FOOTER } else { FOOTER };
    f.render_widget(
        Paragraph::new(vec![
            Line::raw(fit_footer(keys, areas.footer.width as usize)),
            Line::raw(view.status_line.to_string()),
        ]),
        areas.footer,
    );
    if view.show_help {
        draw_help_overlay(f, f.area());
    }
}

fn run_activate(
    rows: &[TreeRow],
    idx: usize,
    expanded: &mut HashSet<String>,
    status_line: &mut String,
) {
    match activate_kind(rows, idx) {
        ActivateKind::Attach => {
            if let Some(s) = session_at_row(rows, idx) {
                match leave_nav_to_session(&s.name) {
                    Ok(()) => *status_line = format!("switched to {}", s.name),
                    Err(e) => *status_line = format!("switch: {e}"),
                }
            }
        }
        ActivateKind::DormantHint => {
            *status_line = "dormant: restore it from Fleet (Alt-P)".into();
        }
        ActivateKind::ToggleFold => {
            toggle_row_fold(rows, idx, expanded);
        }
    }
}

/// Toggle / open the navigator for `client`, or run the in-session Fleet loop.
pub(crate) fn cmd_nav(client: Option<String>, in_session: bool) -> ExitCode {
    if std::env::var_os("TMUX").is_none() {
        eprintln!("cdamux nav: must run inside tmux");
        return ExitCode::from(1);
    }
    if in_session {
        return run_nav();
    }
    let client = match client.map_or_else(default_client, Ok) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cdamux nav: {e}");
            return ExitCode::from(1);
        }
    };
    match toggle_nav_client(&client) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cdamux nav: {e}");
            ExitCode::from(1)
        }
    }
}

fn run_nav() -> ExitCode {
    if let Err(e) = ensure_nav_session() {
        eprintln!("cdamux nav --in-session: {e}");
        return ExitCode::from(1);
    }
    let cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    cdamux_core::set_ascii_icons(cfg.ui.ascii_icons);
    let group_by = cfg.sessions.group_by;
    let build = |keep: &[&std::path::Path]| {
        build_project_session_tree_ex(
            &cfg.projects,
            cfg.daemon.idle_seconds_for_needs_input,
            cfg.daemon.working_warn_seconds,
            group_by,
            keep,
        )
    };
    let mut tree = build(&[]);
    let mut expanded = default_expanded(&tree, group_by);
    let mut status = StatusCache::new(Duration::from_millis(500));
    let mut selected_row = focus_session_in_tree(&tree, &mut expanded, "", group_by, false, &status);

    let (mut terminal, _guard) = match TerminalGuard::enter() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("nav: terminal setup failed: {e}");
            return ExitCode::from(1);
        }
    };

    let mut status_line = format!("navigator · {NAV_SESSION_NAME}");
    let mut hovered_row: Option<usize> = None;
    let mut show_help = false;
    let mut pending_dismiss: Option<String> = None;
    let mut tree_iv = Interval::new(Duration::from_millis(2000));
    let mut tree_dirty = true;
    let mut needs_draw = true;
    let mut graph = GraphPane::new(cdamux_core::log::log_dir().ok(), cdamux_core::orch_agents_dir());
    graph.list_hosts = || list_tmux_sessions_strict().map(|s| s.into_iter().map(|s| s.name).collect());
    graph.done_hours = cfg.graph.done_hours;
    let mut graph_iv = Interval::new(Duration::from_millis(800));
    let mut card: Option<String> = None;

    loop {
        let now = Instant::now();
        let repos = tree.nodes.iter().map(|n| n.project.path.as_path());
        needs_draw |= status.refresh(repos, now);
        let repos = tree.nodes.iter().map(|n| n.project.path.as_path());
        needs_draw |= status.refresh_runs(repos, now);
        let names = tree
            .nodes
            .iter()
            .flat_map(|n| &n.sessions)
            .chain(&tree.global)
            .chain(&tree.unassigned)
            .map(|s| s.name.as_str());
        needs_draw |= status.refresh_subagents(names, now);
        tree_dirty |= status.refresh_registry(now);

        let mut anchor: Option<String> = None;
        if tree_dirty || tree_iv.due(now) {
            let old = flatten_tree(&tree, &expanded, group_by, false, &status);
            anchor = session_at_row(&old, selected_row).map(|s| s.name.clone());
            let keep: Vec<&std::path::Path> = status.records().iter().map(|r| r.cwd.as_path()).collect();
            tree = build(&keep);
            tree_iv.mark(now);
            tree_dirty = false;
            needs_draw = true;
        }
        let rows = flatten_tree(&tree, &expanded, group_by, false, &status);
        selected_row = reanchor_selection(&rows, selected_row, anchor.as_deref());
        if hovered_row.is_some_and(|h| h >= rows.len()) {
            hovered_row = None;
        }

        let size = terminal.size().unwrap_or_default();
        let term = Rect::new(0, 0, size.width, size.height);
        if nav_layout(term).graph.is_some() {
            needs_draw |= status.refresh_marks(now);
            let due = graph_iv.due(now);
            if due {
                graph_iv.mark(now);
            }
            needs_draw |= sync_graph(&mut graph, term, due, &rows, selected_row, &tree, &status);
        }

        if needs_draw {
            needs_draw = false;
            crate::link_ui::draw(&mut terminal, |f| {
                let view = NavView {
                    rows: &rows,
                    selected_row,
                    hovered_row,
                    status_line: &status_line,
                    show_help,
                    scene: graph.scene.as_ref(),
                    card: card.as_deref(),
                };
                draw_nav(f, view)
            })
            .ok();
        }

        if !event::poll(Duration::from_millis(100)).unwrap_or(false) {
            continue;
        }
        needs_draw = true;
        match event::read() {
            Ok(Event::Mouse(m)) => {
                let Ok(size) = terminal.size() else { continue };
                let term = Rect {
                    x: 0,
                    y: 0,
                    width: size.width,
                    height: size.height,
                };
                match m.kind {
                    MouseEventKind::Moved => {
                        let next = tree_row_at(term, m.column, m.row, rows.len(), selected_row);
                        if next != hovered_row {
                            hovered_row = next;
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left) if !show_help => {
                        if let Some(idx) = tree_row_at(term, m.column, m.row, rows.len(), selected_row) {
                            selected_row = idx;
                            card = None;
                            run_activate(&rows, selected_row, &mut expanded, &mut status_line);
                            continue;
                        }
                        let scene = graph.scene.as_ref();
                        let hit = graph_card_at(term, m.column, m.row, scene, card.as_deref());
                        if let Some(node) = hit.and_then(|i| scene?.nodes.get(i)) {
                            status_line = format!("card {} · {}", node.id, node.status);
                            card = Some(node.id.clone());
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Key(key)) => {
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                    break;
                }
                if show_help {
                    if key.code == KeyCode::Char('?') || key.code == KeyCode::Esc {
                        show_help = false;
                    }
                    continue;
                }
                let dismiss_armed = pending_dismiss.take();
                match map_key_event(key) {
                    DashboardAction::Quit => {
                        // Hide: switch-client away; keep this process so Alt-N finds a live nav.
                        if let Err(e) = leave_nav_to_session(&nav_return_or_home()) {
                            status_line = format!("quit: {e}");
                        }
                    }
                    DashboardAction::ToggleHelp => show_help = true,
                    action @ (DashboardAction::SelectNext | DashboardAction::SelectPrev) => {
                        let delta = if action == DashboardAction::SelectNext { 1 } else { -1 };
                        selected_row = move_selection(&rows, selected_row, delta);
                        card = None;
                    }
                    action @ (DashboardAction::GraphMode | DashboardAction::PinFocus) => {
                        let wide = terminal.size().is_ok_and(|s| s.width >= WIDE_FROM);
                        status_line = if !wide {
                            format!("graph: needs {WIDE_FROM} columns")
                        } else if action == DashboardAction::GraphMode {
                            graph.toggle_mode().into()
                        } else {
                            graph.toggle_pin().into()
                        };
                    }
                    DashboardAction::Collapse => set_row_fold(&rows, selected_row, &mut expanded, false),
                    DashboardAction::Expand => set_row_fold(&rows, selected_row, &mut expanded, true),
                    DashboardAction::Attach => {
                        run_activate(&rows, selected_row, &mut expanded, &mut status_line);
                    }
                    DashboardAction::KillSession => {
                        if let Some(s) = session_at_row(&rows, selected_row) {
                            // Same permanent kill as Fleet `x`: finalized, never restored.
                            match kill_permanent(&s.name) {
                                Ok(_) => {
                                    status_line = format!("killed {}", s.name);
                                    tree_dirty = true;
                                }
                                Err(e) => status_line = format!("kill: {e}"),
                            }
                        }
                    }
                    DashboardAction::Dismiss => {
                        if dormant_at_row(&rows, selected_row).is_some() {
                            status_line = "dismiss: resumable dormant kept (ADR-009)".into();
                        } else if let Some(row) = child_at_row(&rows, selected_row) {
                            match dismiss_child(row, dismiss_armed.as_deref()) {
                                DismissOutcome::Confirm(token, msg) => {
                                    pending_dismiss = Some(token);
                                    status_line = msg;
                                }
                                DismissOutcome::Done(msg) => {
                                    tree_dirty = true;
                                    status_line = msg;
                                    selected_row = selected_row.saturating_sub(1);
                                }
                                DismissOutcome::Rejected(msg) => status_line = msg.into(),
                            }
                        } else {
                            status_line =
                                "dismiss: select a finished or orphan run/worker".into();
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_render::{assert_snapshot, fixture_rows, render};
    use cdamux_core::focus_graph::FocusGraph;
    use serde_json::json;

    fn view<'a>(rows: &'a [TreeRow], scene: Option<&'a GraphScene>) -> NavView<'a> {
        NavView { rows, selected_row: 2, hovered_row: None, status_line: "ok", show_help: false, scene, card: None }
    }

    /// `b` waits for `a`.
    fn scene() -> GraphScene {
        let log = [
            json!({"type": "task.create", "data": {"id": "a", "title": "lexer", "status": "done"}}),
            json!({"type": "task.create", "data": {"id": "b", "title": "printer"}}),
            json!({"type": "task.edge", "data": {"from": "b", "to": "a"}}),
        ];
        let graph = FocusGraph::build(&cdamux_core::task::Tasks::fold(&log), &[], &[]);
        GraphScene::new(&graph, 0)
    }

    /// First cell of `needle` under the header line (it names the focused task).
    fn cell_of(lines: &[String], needle: &str) -> (u16, u16) {
        let mut below = lines.iter().enumerate().skip(1);
        let found = below.find_map(|(y, l)| Some((l[..l.find(needle)?].chars().count(), y)));
        let (x, y) = found.unwrap_or_else(|| panic!("no {needle}: {lines:#?}"));
        (x as u16, y as u16)
    }

    #[test]
    fn the_graph_joins_the_tree_from_160_columns() {
        let (rows, scene) = (fixture_rows(), scene());
        for (w, name) in [(159, "nav-159x16"), (160, "nav-160x16")] {
            assert_snapshot(name, &render(w, 16, |f| draw_nav(f, view(&rows, Some(&scene)))));
        }
    }

    #[test]
    fn a_click_on_a_row_and_on_a_card_select_the_right_item() {
        let (rows, scene) = (fixture_rows(), scene());
        let term = Rect::new(0, 0, 160, 16);
        let lines = render(160, 16, |f| draw_nav(f, view(&rows, Some(&scene))));
        let (x, y) = cell_of(&lines, "alpha-42");
        assert_eq!(tree_row_at(term, x, y, rows.len(), 2), Some(2));
        assert_eq!(graph_card_at(term, x, y, Some(&scene), None), None);
        for (title, id) in [("lexer", "a"), ("printer", "b")] {
            let (x, y) = cell_of(&lines, title);
            let hit = graph_card_at(term, x, y, Some(&scene), None).expect("card");
            assert_eq!(scene.nodes[hit].id, id);
            assert_eq!(tree_row_at(term, x, y, rows.len(), 2), None);
        }
        let narrow = Rect::new(0, 0, 159, 16);
        let (x, y) = cell_of(&lines, "lexer");
        assert_eq!(graph_card_at(narrow, x, y, Some(&scene), None), None);
    }

    #[test]
    fn below_160_columns_the_graph_is_neither_loaded_nor_refreshed() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("log");
        let put = |id: &str| {
            let event = cdamux_core::log::NewEvent::new("task.create", json!({"id": id, "title": id}));
            cdamux_core::log::append_at(&log, event, cdamux_core::log::now_millis(), 8 << 20).unwrap();
        };
        put("a");
        let mut graph = GraphPane::new(Some(log.clone()), None);
        let rows = fixture_rows();
        let tree = ProjectSessionTree { global: Vec::new(), nodes: Vec::new(), unassigned: Vec::new() };
        let status = StatusCache::new(Duration::from_millis(500));
        let mut sync = |w: u16, due| {
            let changed = sync_graph(&mut graph, Rect::new(0, 0, w, 16), due, &rows, 6, &tree, &status);
            (changed, graph.feed.tasks.tasks.len(), graph.scene.is_some())
        };
        assert_eq!(sync(159, true), (false, 0, false), "not loaded");
        assert_eq!(sync(160, true), (true, 1, true));
        put("b");
        assert_eq!(sync(159, true), (false, 1, true), "not refreshed");
        assert_eq!(sync(160, true), (true, 2, true));
    }

    #[test]
    fn nav_footer_lists_prd_binds() {
        for part in ["j/k", "⏎", "d", "x", "?", "q"] {
            assert!(FOOTER.contains(part), "{FOOTER}");
        }
    }

    #[test]
    fn narrow_layout_keeps_tree_and_footer() {
        let rows = fixture_rows();
        let lines = render(40, 16, |f| draw_nav(f, view(&rows, None)));
        assert_snapshot("nav-40x16", &lines);
    }

    #[test]
    fn activate_kind_matches_sidebar() {
        let rows = fixture_rows();
        assert_eq!(activate_kind(&rows, 0), ActivateKind::ToggleFold);
        assert_eq!(activate_kind(&rows, 1), ActivateKind::Attach);
    }
}

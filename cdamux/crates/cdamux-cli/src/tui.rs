//! Full-screen ratatui dashboard (default `cdamux` with no subcommand).

use crate::app_tabs::{tab_at_column, AppTab, cycle_group_by};
use crate::fleet_draw::{
    draw_app_screen, draw_rename_modal, preview_row_at, row_index_from_mouse, scroll_preview,
    side_tab_at, DrawState, FocusArea, RenameState, SideTab, draw_events_overlay, EventsView,
};
use cdamux_core::event_tail;
use crate::graph_view::{worker_steps_text, GraphPane};
use crate::dismiss::{dismiss_child, DismissOutcome};
use crate::fleet_tree::{
    child_at_row, clamp_selection, default_expanded, dormant_at_row, fleet_attention_hint,
    flatten_tree, focus_session_in_tree, graph_target_at_row, link_at_row, move_selection,
    orch_repo_at_row, project_runs_text, reanchor_selection, session_at_row, toggle_fold_all,
    set_row_fold, toggle_row_fold, TreeRow, fleet_summary, tree_node_key,
};
use crate::keymap::{map_key_event, DashboardAction};
use crate::link_ui::{self, open_target, run_command, OpenTarget};
use cdamux_core::focus_graph::{FocusKind, FocusNode};
use cdamux_core::{tmux_has_session, OrchWorkerStatus};
use crate::refresh::{sidecar_step, Interval, Sidecar, StatusCache};
use crate::settings_form::SettingsForm;
use crate::widgets::edit_text;
use crate::spawn_modal::{
    hinted_agent_index, draw_modal, draw_overlay_scrim, on_key as spawn_modal_on_key, ModalState, SpawnHint,
    SpawnModalAction,
};
use cdamux_core::{
    build_project_session_tree_ex, AgentLinks, capture_pane_text, config_path,
    current_tmux_session, kill_permanent, load_config, preferred_spawn_agent,
    rename_tmux_session,
    configured_agent_ids, resolve_agent_command, reply_to_ask_ref, restore_one, restore_targets,
    send_to_session,
    session_name_for_path, spawn_tmux_session_with_layout, switch_client_to_session, tail_lines,
    transcript_tail, unique_session_name, ChildKind, ChildRow, Config, EnrichedSession,
    PaneLayout, PendingAsk, PreviewSource, ProjectSessionTree, session_registry, SessionChrome,
    foam_doc_at, list_tmux_sessions_strict, open_doc, run_opener, OpenTargetDoc, OPEN_WAIT,
};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyModifiers,
    MouseButton, MouseEventKind,
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io::{self, stdout, Stdout};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

enum RenameAction {
    Continue,
    Cancel,
    Confirm,
}

fn rename_on_key(state: &mut RenameState, key: KeyEvent) -> RenameAction {
    match key.code {
        KeyCode::Esc => RenameAction::Cancel,
        KeyCode::Enter => RenameAction::Confirm,
        _ => {
            // tmux session names: ASCII only.
            edit_text(&mut state.input, key, |c| c.is_ascii());
            RenameAction::Continue
        }
    }
}

fn fork_selected_session(cfg: &Config, s: &EnrichedSession) -> Result<String, String> {
    let path = PathBuf::from(&s.path);
    if s.path.is_empty() || !path.is_dir() {
        return Err("session has no project directory to fork".into());
    }
    let base = unique_session_name(&session_name_for_path(&path));
    let ids = configured_agent_ids(&cfg.agents);
    let hint = SpawnHint { agent: Some(s.agent.clone()), ..Default::default() };
    let agent = match hinted_agent_index(&hint, &ids) {
        Some(i) => ids[i].clone(),
        None => preferred_spawn_agent(&cfg.agents),
    };
    let cmd = resolve_agent_command(&cfg.agents, &agent).map_err(|e| e.to_string())?;
    match spawn_tmux_session_with_layout(
        &base,
        &path,
        &cmd,
        PaneLayout::Single,
        false,
        Some(agent.as_str()),
        Some(s.name.as_str()),
    ) {
        Ok(o) => Ok(format!("forked '{}' with {}{}", base, agent, o.note())),
        Err(e) => Err(e.to_string()),
    }
}

/// Spawn modal context from the Fleet selection (`n` only reaches Fleet).
fn spawn_hint(tree: &ProjectSessionTree, rows: &[TreeRow], idx: usize) -> SpawnHint {
    let selected = session_at_row(rows, idx);
    let repo = orch_repo_at_row(rows, idx);
    let node = tree.nodes.iter().find(|n| {
        selected.is_some_and(|s| n.sessions.iter().any(|x| x.name == s.name))
            || repo.as_deref() == Some(n.project.path.to_string_lossy().as_ref())
    });
    let sessions = node.map_or(&[][..], |n| n.sessions.as_slice());
    SpawnHint {
        session: selected.or(sessions.first()).map(|s| s.name.clone()),
        agent: selected
            .map(|s| s.agent.clone())
            .or_else(|| dormant_at_row(rows, idx).map(|r| r.agent.clone())),
        project_agents: sessions.iter().map(|s| s.agent.clone()).collect(),
    }
}

/// Repository of the selected row: its project node, else the row's own directory.
fn foam_repo(tree: &ProjectSessionTree, rows: &[TreeRow], idx: usize) -> Option<PathBuf> {
    let node = session_at_row(rows, idx).and_then(|s| {
        tree.nodes.iter().find(|n| n.sessions.iter().any(|x| x.name == s.name))
    });
    // Grouped by something else than project, a node is not a directory.
    node.map(|n| n.project.path.clone())
        .filter(|p| p.is_absolute())
        .or_else(|| orch_repo_at_row(rows, idx).map(PathBuf::from))
}

/// Open `target` off the UI thread (project discovery, git and the app); the status
/// line arrives on `done`.
fn spawn_open(cfg: &Config, target: OpenTargetDoc, done: &mpsc::Sender<String>) {
    let (open, projects, done) = (cfg.open.clone(), cfg.projects.clone(), done.clone());
    std::thread::spawn(move || {
        let out = open_doc(&open, &projects, &target, &|argv| run_opener(argv, OPEN_WAIT));
        let _ = done.send(out.unwrap_or_else(|e| e));
    });
}

/// Inside a tmux popup (`display-popup` sets `TMUX` but no `TMUX_PANE`).
fn in_tmux_popup() -> bool {
    std::env::var_os("TMUX").is_some() && std::env::var_os("TMUX_PANE").is_none()
}

/// Inside tmux: switch the client and return a status line. Outside: `None`,
/// the caller exits the dashboard and attaches.
fn switch_or_attach(name: &str) -> Option<Result<String, String>> {
    std::env::var_os("TMUX")?;
    Some(
        switch_client_to_session(name)
            .map(|()| format!("attached {name} — M-u or agent exit reopens cdamux"))
            .map_err(|e| format!("attach: {e}")),
    )
}

fn fetch_preview(session_name: &str, max_lines: u32) -> String {
    let lines = max_lines.clamp(10, 500) as i32;
    match capture_pane_text(session_name, lines, true) {
        Ok(t) if t.trim().is_empty() => "(empty pane)".to_string(),
        Ok(t) => t,
        Err(_) => "(preview unavailable)".to_string(),
    }
}

/// Preview text for a child row: its pane, or its file tail (sub-agent transcripts are
/// formatted, logs raw); `None` when the row has no source.
fn preview_source_text(row: &ChildRow, max_lines: u32) -> Option<String> {
    let n = max_lines.clamp(10, 500) as usize;
    match &row.preview {
        PreviewSource::Pane(name) => Some(fetch_preview(name, max_lines)),
        PreviewSource::FileTail(path) if row.kind == ChildKind::Subagent => {
            Some(transcript_tail(path, n))
        }
        PreviewSource::FileTail(path) => Some(match tail_lines(path, n) {
            Ok(t) if t.trim().is_empty() => format!("(empty file {})", path.display()),
            Ok(t) => t,
            Err(e) => format!("(cannot read {}: {e})", path.display()),
        }),
        PreviewSource::None => None,
    }
}

pub(crate) struct TerminalGuard;

impl TerminalGuard {
    pub(crate) fn enter() -> io::Result<(Terminal<CrosstermBackend<Stdout>>, Self)> {
        crossterm::terminal::enable_raw_mode()?;
        crossterm::execute!(
            stdout(),
            crossterm::terminal::EnterAlternateScreen,
            EnableMouseCapture,
        )?;
        let backend = CrosstermBackend::new(stdout());
        let terminal = Terminal::new(backend)?;
        Ok((terminal, Self))
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            stdout(),
            DisableMouseCapture,
            crossterm::terminal::LeaveAlternateScreen,
        );
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

pub fn run_dashboard() -> ExitCode {
    let mut cfg = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };

    cdamux_core::set_ascii_icons(cfg.ui.ascii_icons);
    let mut app_tab = AppTab::Fleet;
    let mut settings = SettingsForm::new(config_path());
    let config_path_display = config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "(unknown)".into());

    // `G` changes the view and marks Settings `group_by` unsaved; only `S` writes it.
    let mut view_group_by = cfg.sessions.group_by;
    let group_by = view_group_by;
    let tree = build_project_session_tree_ex(
        &cfg.projects,
        cfg.daemon.idle_seconds_for_needs_input,
        cfg.daemon.working_warn_seconds,
        group_by,
        &[],
    );
    let mut expanded = default_expanded(&tree, group_by);
    let mut waiting_only = false;
    let mut show_help = false;
    let mut status = StatusCache::new(Duration::from_millis(500));
    // Opened over a session (popup): start on it, its project unfolded.
    let mut selected_row = current_tmux_session()
        .map(|name| focus_session_in_tree(&tree, &mut expanded, &name, group_by, false, &status))
        .unwrap_or(0);
    let mut side_tab = SideTab::Preview;
    let mut focus = FocusArea::Tree;
    let mut composer_line = String::new();
    // Target and question the composer was opened on.
    let mut composer_pin: Option<(ComposerTarget, Option<PendingAsk>)> = None;
    let mut preview_text = String::new();
    let mut preview_for_session: Option<String> = None;
    // Only gathered for a session row: tmux is never queried with an empty target.
    let mut session_chrome: Option<SessionChrome> = None;
    let mut graph = GraphPane::new(cdamux_core::log::log_dir().ok(), cdamux_core::orch_agents_dir());
    graph.list_hosts = || list_tmux_sessions_strict().map(|s| s.into_iter().map(|s| s.name).collect());
    // Full-screen Graph view (`g`), and the id of its selected node (none = the focus).
    let mut graph_full = false;
    let mut graph_cursor: Option<String> = None;
    // `r`: a snapshot of the events, taken when opened.
    let mut events_view: Option<EventsView> = None;
    let mut status_line = String::new();
    let (open_done, opened) = mpsc::channel::<String>();
    // Dormant row `x` was pressed on once: a second `x` on it forgets the record.
    let mut pending_forget: Option<String> = None;
    // Multi-entity dismiss: second `d` on the same token applies (#336).
    let mut pending_dismiss: Option<String> = None;

    let (mut terminal, _guard) = match TerminalGuard::enter() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("dashboard: terminal setup failed: {e}");
            return ExitCode::from(1);
        }
    };

    let mut should_quit = false;
    let mut attach_name: Option<String> = None;
    let mut spawn_overlay: Option<ModalState> = None;
    let mut rename_overlay: Option<RenameState> = None;
    let mut review_session: Option<String> = None;
    let mut fleet_tree_rect: Option<ratatui::layout::Rect> = None;
    let mut sidecar_preview_rect: Option<ratatui::layout::Rect> = None;
    let mut side_tabs_rect: Option<ratatui::layout::Rect> = None;
    let mut preview_scroll = 0usize;
    let mut cached_tree = tree;
    // Per-tab data refreshed with the tree, never on every 100 ms poll.
    let mut cached_tab = app_tab;
    let mut tree_dirty = true;
    // One interval per source; the 100 ms poll only handles input.
    let mut tree_iv = Interval::new(Duration::from_millis(2000));
    let mut preview_iv = Interval::new(Duration::from_millis(800));
    let mut graph_iv = Interval::new(Duration::from_millis(800));
    // Redraw on input or when a refresh changed something visible.
    let mut needs_draw = true;

    while !should_quit && attach_name.is_none() && review_session.is_none() {
        let now = Instant::now();
        let group_by = view_group_by;
        let mut anchor: Option<String> = None;
        for message in opened.try_iter() {
            status_line = message;
            needs_draw = true;
        }
        let repos = cached_tree.nodes.iter().map(|n| n.project.path.as_path());
        needs_draw |= status.refresh(repos, now);
        let repos = cached_tree.nodes.iter().map(|n| n.project.path.as_path());
        needs_draw |= status.refresh_runs(repos, now);
        let names = cached_tree
            .nodes
            .iter()
            .flat_map(|n| &n.sessions)
            .chain(&cached_tree.global)
            .chain(&cached_tree.unassigned)
            .map(|s| s.name.as_str());
        needs_draw |= status.refresh_subagents(names, now);
        needs_draw |= status.refresh_checks(now);
        needs_draw |= status.refresh_marks(now);
        tree_dirty |= status.refresh_registry(now);
        if tree_dirty || app_tab != cached_tab || tree_iv.due(now) {
            // Remember the selected session by name: rows shift when sessions come and go.
            let old_rows = flatten_tree(&cached_tree, &expanded, group_by, waiting_only, &status);
            anchor = session_at_row(&old_rows, selected_row)
                .map(|s| s.name.clone())
                .or_else(|| dormant_at_row(&old_rows, selected_row).map(|r| r.name.clone()));
            let keep: Vec<&std::path::Path> = status.records().iter().map(|r| r.cwd.as_path()).collect();
            cached_tree = build_project_session_tree_ex(
                &cfg.projects,
                cfg.daemon.idle_seconds_for_needs_input,
                cfg.daemon.working_warn_seconds,
                group_by,
                &keep,
            );
            // One `sh` per agent: probe on entering Settings, not every tree refresh.
            if app_tab == AppTab::Settings && cached_tab != AppTab::Settings {
                settings.refresh_agent_path(&cfg);
            }
            cached_tab = app_tab;
            tree_iv.mark(now);
            tree_dirty = false;
            needs_draw = true;
        }
        let tree = &cached_tree;
        let rows = flatten_tree(tree, &expanded, group_by, waiting_only, &status);
        selected_row = reanchor_selection(&rows, selected_row, anchor.as_deref());

        let preview_max = cfg.ui.preview_max_lines;
        let session = session_at_row(&rows, selected_row);
        if let Some(s) = session {
            let session_changed = preview_for_session.as_deref() != Some(s.name.as_str());
            match sidecar_step(
                true,
                session_changed,
                side_tab == SideTab::Preview && !graph_full,
                &mut preview_iv,
                now,
            ) {
                Sidecar::Load => {
                    preview_scroll = 0;
                    preview_text = fetch_preview(&s.name, preview_max);
                    preview_for_session = Some(s.name.clone());
                    session_chrome = Some(SessionChrome::gather(&s.name, &s.path));
                    needs_draw = true;
                }
                Sidecar::Poll => {
                    let text = fetch_preview(&s.name, preview_max);
                    needs_draw |= text != preview_text;
                    preview_text = text;
                    if let Some(c) = session_chrome.as_mut() {
                        let before = c.clone();
                        c.refresh_volatile(&s.name);
                        needs_draw |= *c != before;
                    }
                }
                Sidecar::Idle => {}
            }
        } else if orch_repo_at_row(&rows, selected_row).is_some() {
            session_chrome = None;
            match rows.get(selected_row) {
                Some(TreeRow::Child { row, project_path, .. }) => {
                    // Session names cannot contain ':', so this key never matches a session.
                    let key = format!("child:{}:{:?}", row.id, row.preview);
                    let changed = preview_for_session.as_deref() != Some(key.as_str());
                    if changed {
                        preview_scroll = 0;
                    }
                    let text = if row.kind == ChildKind::Run {
                        Some(format!(
                            "orch run {}\nstatus {}\n\nGraph tab and g show this run.",
                            row.id, row.label
                        ))
                    } else if row.preview == PreviewSource::None && row.kind == ChildKind::Subagent {
                        Some(format!("sub-agent {}\n\n(no transcript yet)", row.label))
                    } else if row.preview == PreviewSource::None {
                        // StatusCache (refresh scheduler) already holds CDAMUX agents: no I/O per tick.
                        let worker = status
                            .workers(std::path::Path::new(project_path))
                            .iter()
                            .find(|w| w.id == row.id);
                        Some(format!(
                            "orch worker #{}\n{}\n\n{}\n\n(no tmux pane — headless orch)",
                            row.id,
                            row.label,
                            worker_steps_text(worker)
                        ))
                    } else {
                        // Pane / file tail: tmux or disk I/O, so only on the preview interval.
                        let visible = side_tab == SideTab::Preview && !graph_full;
                        match sidecar_step(true, changed, visible, &mut preview_iv, now) {
                            Sidecar::Idle => None,
                            Sidecar::Load | Sidecar::Poll => {
                                preview_source_text(row, preview_max)
                            }
                        }
                    };
                    if let Some(text) = text {
                        // Step durations tick: redraw only when the text moved.
                        needs_draw |= text != preview_text;
                        preview_text = text;
                    }
                    preview_for_session = Some(key);
                }
                Some(TreeRow::Project {
                    name,
                    path,
                    worker_count,
                    session_count,
                    ..
                }) => {
                    preview_for_session = None;
                    preview_scroll = 0;
                    preview_text = format!(
                        "project {name}\nsessions: {session_count} · orch workers: {worker_count}\n\nExpand for runs/workers/sessions; Graph tab shows the latest run.{}",
                        project_runs_text(&status, path)
                    );
                }
                Some(TreeRow::Dormant { record, .. }) => {
                    preview_for_session = None;
                    preview_scroll = 0;
                    preview_text = format!(
                        "dormant session {}\nagent {} · conversation {}\ncwd {}\n\nEnter restores it · x twice forgets it.",
                        record.name,
                        record.agent,
                        record.agent_session_id.as_deref().unwrap_or("unknown (restores fresh)"),
                        record.cwd.display()
                    );
                }
                _ => {
                    preview_for_session = None;
                    preview_scroll = 0;
                    preview_text = "(select a session for preview)".to_string();
                }
            }
        } else {
            preview_for_session = None;
            session_chrome = None;
            preview_scroll = 0;
            preview_text = "(select a session for preview)".to_string();
        }
        let graph_visible = app_tab == AppTab::Fleet && (side_tab == SideTab::Graph || graph_full);
        if graph_visible {
            let target = graph_target_at_row(&rows, selected_row, tree, &status);
            let due = graph_iv.due(now);
            if due {
                graph_iv.mark(now);
            }
            graph.row_repo = orch_repo_at_row(&rows, selected_row).unwrap_or_default();
            graph.done_hours = cfg.graph.done_hours;
            graph.marks.clone_from(&status.marks);
            needs_draw |= graph.update(true, due, &target, agent_at_row(&rows, selected_row).as_deref());
            // The step bar of a running worker counts time.
            needs_draw |= due && graph_full;
        }
        let cursor = graph.scene.as_ref().map_or(0, |s| s.position(graph_cursor.as_deref()));
        let no_links = AgentLinks::default();
        let links = session.map_or(&no_links, |s| &s.links);

        // Session rows always get a composer; worker ChildRows only when a pending ask
        // needs an `answer` (plan-257).
        // While typing, the target stays the one the composer was opened on: rows move.
        let (composer_session, composer_answer, composer_agent_id) = match &composer_pin {
            Some((target, _)) if focus == FocusArea::Composer => target.clone(),
            _ => composer_target(&rows, selected_row),
        };
        let composer_session = composer_session.as_deref();

        let attention = fleet_attention_hint(&rows);
        let help_status_owned = if app_tab == AppTab::Settings {
            if settings.status.is_empty() {
                status_line.clone()
            } else {
                settings.status.clone()
            }
        } else {
            status_line.clone()
        };
        // The question being answered takes the whole status row.
        let question = composer_pin
            .as_ref()
            .filter(|_| focus == FocusArea::Composer)
            .and_then(|(_, ask)| ask.as_ref())
            .map(|ask| format!("ask: {}", ask.text.replace('\n', " ")));
        let help_status = if let Some(question) = question {
            question
        } else if attention.is_empty() {
            help_status_owned
        } else if help_status_owned.is_empty() {
            attention
        } else {
            format!("{attention}  |  {help_status_owned}")
        };

        let modal_open = spawn_overlay.is_some() || rename_overlay.is_some();
        if needs_draw {
            needs_draw = false;
            // Counted over everything, whatever is folded or filtered.
            // The summary holds glyphs and is built before the frame sets this.
            cdamux_core::set_ascii_icons(cfg.ui.ascii_icons);
            let summary = if app_tab == AppTab::Fleet {
                let open = tree.nodes.iter().map(|n| tree_node_key(n, group_by)).collect();
                let counts = fleet_summary(&flatten_tree(tree, &open, group_by, false, &status));
                with_today(counts, status.marks.today.as_deref())
            } else {
                String::new()
            };
            link_ui::draw(&mut terminal, |f| {
                    if modal_open {
                        draw_overlay_scrim(f);
                        if let Some(overlay) = &mut spawn_overlay {
                            draw_modal(f, overlay);
                        }
                        if let Some(overlay) = &rename_overlay {
                            draw_rename_modal(f, overlay);
                        }
                    } else {
                        draw_app_screen(
                            f,
                            app_tab,
                            DrawState {
                                rows: &rows,
                                selected_row,
                                side_tab,
                                focus,
                                preview_text: &preview_text,
                                preview_scroll,
                                links,
                                graph: graph.scene.as_ref(),
                                graph_view: graph_full.then_some(cursor),
                                composer_line: &composer_line,
                                composer_session,
                                composer_answer,
                                session_chrome: session_chrome.as_ref(),
                                status_line: help_status.as_str(),
                                summary: &summary,
                                marks: &status.marks,
                            },
                            &cfg,
                            &settings,
                            &config_path_display,
                            group_by,
                            waiting_only,
                            show_help,
                            &mut fleet_tree_rect,
                            &mut sidecar_preview_rect,
                            &mut side_tabs_rect,
                        );
                        if let Some(view) = &events_view {
                            draw_events_overlay(f, f.area(), view, cdamux_core::log::now_millis());
                        }
                    }
                })
                .ok();
        }

        if event::poll(Duration::from_millis(100)).unwrap_or(false) {
            needs_draw = true;
            match event::read() {
                // The events overlay owns the screen: no click reaches what it hides.
                Ok(Event::Mouse(_)) if events_view.is_some() => continue,
                Ok(Event::Mouse(m)) => {
                    // Tab row click → same as digit keys (gaps ignored).
                    if m.kind == MouseEventKind::Down(MouseButton::Left)
                        && spawn_overlay.is_none()
                        && rename_overlay.is_none()
                        && !(app_tab == AppTab::Settings && settings.modal.is_some())
                        && m.row == 0
                    {
                        if let Some(tab) = tab_at_column(m.column) {
                            app_tab = tab;
                        }
                        continue;
                    }
                    let wheel = match m.kind {
                        MouseEventKind::ScrollUp => -3,
                        MouseEventKind::ScrollDown => 3,
                        _ => 0,
                    };
                    // shortcut: wheel anywhere scrolls the open modal (no hit test); add one if a second list appears.
                    if let Some(overlay) = spawn_overlay.as_mut() {
                        overlay.scroll_pick(wheel);
                    } else if app_tab == AppTab::Fleet && !graph_full {
                        let strip_tab = (m.kind == MouseEventKind::Down(MouseButton::Left)
                            && rename_overlay.is_none()
                            && !show_help)
                        .then(|| side_tabs_rect.and_then(|a| side_tab_at(a, m.column, m.row)))
                        .flatten();
                        if let Some(tab) = strip_tab {
                            side_tab = tab;
                            focus = FocusArea::Tree;
                        } else if focus != FocusArea::Composer
                            && m.kind == MouseEventKind::Down(MouseButton::Left)
                        {
                            if let Some(area) = fleet_tree_rect {
                                if let Some(idx) =
                                    row_index_from_mouse(
                                        area,
                                        m.column,
                                        m.row,
                                        rows.len(),
                                        selected_row,
                                    )
                                {
                                    selected_row = clamp_selection(&rows, idx);
                                    focus = FocusArea::Tree;
                                    preview_for_session = None;
                                }
                            }
                            // A click on a foam path in the Preview opens it.
                            let hit = sidecar_preview_rect
                                .filter(|_| side_tab == SideTab::Preview && rename_overlay.is_none() && !show_help)
                                .and_then(|a| preview_row_at(&preview_text, preview_scroll, a, m.column, m.row))
                                .and_then(|(line, at)| foam_doc_at(&line, at));
                            if let (Some((token, heading)), Some(base)) =
                                (hit, orch_repo_at_row(&rows, selected_row))
                            {
                                status_line = format!("opening {token}…");
                                let target = OpenTargetDoc::File { base: base.into(), token, heading };
                                spawn_open(&cfg, target, &open_done);
                            }
                        } else if side_tab == SideTab::Preview
                            && focus != FocusArea::Composer
                        {
                            if let Some(area) = sidecar_preview_rect {
                                if m.column >= area.x
                                    && m.column < area.x + area.width
                                    && m.row >= area.y
                                    && m.row < area.y + area.height
                                {
                                    // Wheel up = older lines (scroll counts up from the tail).
                                    preview_scroll = scroll_preview(
                                        preview_scroll,
                                        -wheel,
                                        preview_text.lines().count(),
                                        area.height,
                                    );
                                }
                            }
                        }
                    }
                    continue;
                }
                Ok(Event::Key(key)) => {
                if let Some(ref mut overlay) = spawn_overlay {
                    match spawn_modal_on_key(&cfg, overlay, key) {
                        SpawnModalAction::Continue => continue,
                        SpawnModalAction::DismissCancel => {
                            spawn_overlay = None;
                            continue;
                        }
                        SpawnModalAction::DismissDone { status, session } => {
                            spawn_overlay = None;
                            tree_dirty = true;
                            selected_row = 0;
                            // Land in the new session, like Enter on a Fleet row.
                            match switch_or_attach(&session) {
                                Some(Ok(_)) => {
                                    status_line = status;
                                    // A popup would stay open over it: close it.
                                    should_quit = in_tmux_popup();
                                }
                                Some(Err(e)) => status_line = format!("{status} · {e}"),
                                None => attach_name = Some(session),
                            }
                            continue;
                        }
                    }
                }
                if let Some(ref mut overlay) = rename_overlay {
                    match rename_on_key(overlay, key) {
                        RenameAction::Continue => continue,
                        RenameAction::Cancel => {
                            rename_overlay = None;
                            continue;
                        }
                        RenameAction::Confirm => {
                            let old = overlay.old_name.clone();
                            let new = overlay.input.trim().to_string();
                            rename_overlay = None;
                            if new.is_empty() {
                                status_line = "rename: empty name".into();
                            } else if new == old {
                                status_line = "rename: unchanged".into();
                            } else {
                                match rename_tmux_session(&old, &new) {
                                    Ok(()) => {
                                        let _ = session_registry::rename(&old, &new);
                                        tree_dirty = true;
                                        status_line = format!("renamed {old} {} {new}", cdamux_core::Glyph::Arrow.ch());
                                    }
                                    Err(e) => status_line = format!("rename: {e}"),
                                }
                            }
                            continue;
                        }
                    }
                }
                let ctrl_c = key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('c');
                if events_view.is_some() && !ctrl_c {
                    if matches!(key.code, KeyCode::Esc | KeyCode::Char('r' | 'q')) {
                        events_view = None;
                    }
                    continue;
                }
                // The composer owns every key (n, q, digits) except Ctrl-C and Esc.
                if focus == FocusArea::Composer && app_tab == AppTab::Fleet {
                    if ctrl_c {
                        should_quit = true;
                        continue;
                    }
                    if key.code == KeyCode::Esc {
                        focus = FocusArea::Tree;
                        continue;
                    }
                    if key.code == KeyCode::Enter {
                        if let Some(name) = composer_session {
                            let text = composer_line.clone();
                            let send_result = if composer_answer {
                                if let Some(id) = composer_agent_id.as_deref() {
                                    // From `a`: only the ask that was shown. `Space` answers all.
                                    let shown = composer_pin.as_ref().and_then(|(_, a)| a.as_ref());
                                    reply_to_ask_ref(id, shown.map(|a| a.id.as_str()), &text)
                                        .map(|_| format!("answered {name}"))
                                        .map_err(|e| e.to_string())
                                } else {
                                    Err("answer: missing agent id".into())
                                }
                            } else {
                                send_to_session(name, &text, true)
                                    .map(|_| format!("sent to {name}"))
                                    .map_err(|e| e.to_string())
                            };
                            match send_result {
                                Ok(msg) => {
                                    status_line = msg;
                                    composer_line.clear();
                                    if !composer_answer {
                                        preview_text = fetch_preview(name, preview_max);
                                        preview_for_session = Some(name.to_string());
                                        preview_iv.mark(Instant::now());
                                    }
                                    tree_dirty = true;
                                }
                                Err(e) => status_line = e,
                            }
                        }
                        focus = FocusArea::Tree;
                        continue;
                    }
                    if key.code == KeyCode::Backspace {
                        composer_line.pop();
                        continue;
                    }
                    if let KeyCode::Char(c) = key.code {
                        if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
                            composer_line.push(c);
                        }
                        continue;
                    }
                    continue;
                }

                // Settings modal is exclusive: digits, `q`, `n` go to its text input.
                if app_tab == AppTab::Settings && settings.modal.is_some() && !ctrl_c {
                    settings.handle_key(&mut cfg, key);
                    continue;
                }
                if let KeyCode::Char(c) = key.code {
                    if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
                        if let Some(tab) = AppTab::from_digit(c) {
                            app_tab = tab;
                            continue;
                        }
                    }
                }
                if ctrl_c {
                    should_quit = true;
                    continue;
                }
                if key.code == KeyCode::Char('q')
                    && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
                {
                    should_quit = true;
                    continue;
                }

                if show_help {
                    if key.code == KeyCode::Char('?') || key.code == KeyCode::Esc {
                        show_help = false;
                    }
                    continue;
                }

                if app_tab == AppTab::Settings {
                    // Unhandled keys must not fall through to Fleet actions (x kill, n, …).
                    let before = cfg.sessions.group_by;
                    settings.handle_key(&mut cfg, key);
                    if cfg.sessions.group_by != before {
                        view_group_by = cfg.sessions.group_by;
                    }
                    continue;
                }

                if graph_full {
                    let scene = graph.scene.as_ref();
                    let at = scene.map_or(0, |s| s.position(graph_cursor.as_deref()));
                    let node = scene.and_then(|s| s.nodes.get(at));
                    let step = match key.code {
                        KeyCode::Char(c @ ('h' | 'j' | 'k' | 'l')) => Some(c),
                        KeyCode::Left => Some('h'),
                        KeyCode::Down => Some('j'),
                        KeyCode::Up => Some('k'),
                        KeyCode::Right => Some('l'),
                        _ => None,
                    };
                    if let Some(c) = step {
                        graph_cursor = scene.and_then(|s| s.nodes.get(s.step_from(at, c))).map(|n| n.id.clone());
                        continue;
                    }
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('g') => graph_full = false,
                        KeyCode::Char('r') => match node {
                            Some(node) => {
                                let task = (node.kind == FocusKind::Task).then_some(node.id.as_str());
                                events_view = Some(load_events(&node.title, node.agent.as_deref(), task));
                            }
                            None => status_line = "no graph node selected".into(),
                        },
                        KeyCode::Char('p') => status_line = graph.toggle_pin().into(),
                        KeyCode::Char('v') => status_line = graph.toggle_mode().into(),
                        KeyCode::Char('f') => status_line = graph.cycle_filter(),
                        KeyCode::Char(c @ ('+' | '=' | '-')) => {
                            let cols = crossterm::terminal::size().map_or(0, |s| s.0);
                            graph.resize(if c == '-' { -1 } else { 1 }, cols);
                        }
                        KeyCode::Enter => match node {
                            Some(node) => match node_session(tree, node, scene.and_then(|s| s.worker_of(node))) {
                                Some(name) => match switch_or_attach(&name) {
                                    Some(Ok(msg)) => {
                                        status_line = msg;
                                        tree_dirty = true;
                                    }
                                    Some(Err(e)) => status_line = e,
                                    None => attach_name = Some(name),
                                },
                                None => status_line = format!("no session linked to node {}", node.id),
                            },
                            None => status_line = "no graph node selected".into(),
                        },
                        KeyCode::Char(c @ ('e' | 'o')) => {
                            let repo = node.and_then(|n| scene?.repo_for(n));
                            status_line = match (node, repo) {
                                (Some(node), Some(repo)) if c == 'e' => match card_path(node, repo.as_ref()) {
                                    Some(token) => {
                                        let line = format!("opening {token}…");
                                        let target = OpenTargetDoc::File { base: repo.into(), token, heading: String::new() };
                                        spawn_open(&cfg, target, &open_done);
                                        line
                                    }
                                    None => "no document on this node".into(),
                                },
                                (Some(node), Some(repo)) => match node_link(node, repo.to_string()) {
                                    Some(t) => open_target(&t, &run_command).unwrap_or_else(|e| e),
                                    None => "no PR or issue on this node".into(),
                                },
                                _ => "open: no node or repository".into(),
                            };
                        }
                        _ => {}
                    }
                    continue;
                }

                if side_tab == SideTab::Preview && focus == FocusArea::Tree {
                    let view = sidecar_preview_rect.map_or(1, |r| r.height);
                    let delta = match key.code {
                        KeyCode::PageUp => view.saturating_sub(1).max(1) as isize,
                        KeyCode::PageDown => -(view.saturating_sub(1).max(1) as isize),
                        KeyCode::Char('[') => 3,
                        KeyCode::Char(']') => -3,
                        _ => 0,
                    };
                    if delta != 0 {
                        preview_scroll =
                            scroll_preview(preview_scroll, delta, preview_text.lines().count(), view);
                        continue;
                    }
                }

                // Any other key cancels a pending forget / dismiss.
                let forget_armed = pending_forget.take();
                let dismiss_armed = pending_dismiss.take();
                match map_key_event(key) {
                    DashboardAction::Quit => should_quit = true,
                    DashboardAction::CycleSideTab => side_tab = side_tab.next(),
                    DashboardAction::FocusComposer => {
                        if side_tab == SideTab::Preview && composer_session.is_some() {
                            composer_pin = Some((composer_target(&rows, selected_row), None));
                            focus = FocusArea::Composer;
                        }
                    }
                    DashboardAction::AnswerAsk => match ask_at_row(&rows, selected_row) {
                        // Only a human outside any agent answers an elevate ask (#663).
                        Some(ask) if ask.kind == "elevate" => {
                            status_line = format!("elevate ask {0}: cdamux msg answer {0} --outcome …", ask.id);
                        }
                        Some(ask) => {
                            composer_pin = Some((composer_target(&rows, selected_row), Some(ask.clone())));
                            composer_line.clear();
                            side_tab = SideTab::Preview;
                            focus = FocusArea::Composer;
                        }
                        None => status_line = "no pending ask on this row".into(),
                    },
                    DashboardAction::SelectNext => {
                        selected_row = move_selection(&rows, selected_row, 1);
                        preview_for_session = None;
                    }
                    DashboardAction::SelectPrev => {
                        selected_row = move_selection(&rows, selected_row, -1);
                        preview_for_session = None;
                    }
                    DashboardAction::Collapse => {
                        set_row_fold(&rows, selected_row, &mut expanded, false);
                    }
                    DashboardAction::Expand => {
                        set_row_fold(&rows, selected_row, &mut expanded, true);
                    }
                    DashboardAction::StartReview => {
                        if let Some(s) = session_at_row(&rows, selected_row) {
                            review_session = Some(s.name.clone());
                        } else {
                            status_line = "select a session for review".into();
                        }
                    }
                    DashboardAction::Attach => match rows.get(selected_row) {
                        Some(TreeRow::Session { session: s, .. }) => {
                            match switch_or_attach(&s.name) {
                                Some(Ok(msg)) => {
                                    status_line = msg;
                                    tree_dirty = true;
                                }
                                Some(Err(e)) => status_line = e,
                                None => attach_name = Some(s.name.clone()),
                            }
                        }
                        Some(TreeRow::Dormant { record, .. }) => {
                            let targets = restore_targets(&record.name)
                                .unwrap_or_else(|| vec![record.clone()]);
                            let mut parts = Vec::new();
                            for rec in &targets {
                                parts.push(match restore_one(rec, &cfg.agents) {
                                    Ok(o) => format!("{}: {}", rec.name, o.label()),
                                    Err(e) => format!("{}: error: {e}", rec.name),
                                });
                            }
                            status_line = parts.join("; ");
                            tree_dirty = true;
                        }
                        _ => toggle_row_fold(&rows, selected_row, &mut expanded),
                    },
                    DashboardAction::Spawn => {
                        let hint = spawn_hint(tree, &rows, selected_row);
                        spawn_overlay = Some(ModalState::new(&cfg, &hint));
                    }
                    DashboardAction::OpenLink => {
                        status_line = match link_at_row(&rows, selected_row) {
                            Some(t) => open_target(&t, &run_command).unwrap_or_else(|e| e),
                            None => "no PR or issue on row (need a link, feat/<n>-* branch or orch worker id)"
                                .into(),
                        };
                    }
                    action @ (DashboardAction::OpenFoam | DashboardAction::OpenBoard) => {
                        let sub = if action == DashboardAction::OpenBoard { "foam/board" } else { "foam" };
                        status_line = match foam_repo(tree, &rows, selected_row) {
                            Some(repo) => {
                                spawn_open(&cfg, OpenTargetDoc::Dir { repo, sub }, &open_done);
                                format!("opening {sub}/…")
                            }
                            None => "open: select a project or session row".into(),
                        };
                    }
                    DashboardAction::KillSession => {
                        if let Some(r) = dormant_at_row(&rows, selected_row) {
                            if forget_armed.as_deref() == Some(r.name.as_str()) {
                                status_line = match session_registry::remove(&r.name) {
                                    Ok(()) => format!("forgot {}", r.name),
                                    Err(e) => format!("forget {}: {e}", r.name),
                                };
                            } else {
                                pending_forget = Some(r.name.clone());
                                status_line = format!("forget dormant {}? press x again", r.name);
                            }
                        } else if let Some(s) = session_at_row(&rows, selected_row) {
                            // Closed from cdamux: forgotten by restore and finalized (#307);
                            // an external kill stays restorable. Not used by restart.
                            match kill_permanent(&s.name) {
                                Ok(fin) => {
                                    tree_dirty = true;
                                    status_line = if fin.agents.is_empty() && fin.runs.is_empty() {
                                        format!("killed {}", s.name)
                                    } else {
                                        format!(
                                            "killed {} (finalized {} agent(s), {} run(s))",
                                            s.name,
                                            fin.agents.len(),
                                            fin.runs.len()
                                        )
                                    };
                                    selected_row = selected_row.saturating_sub(1);
                                }
                                Err(e) => status_line = format!("kill: {e}"),
                            }
                        } else {
                            status_line = "select a session to kill (x)".into();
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
                    DashboardAction::ForkSession => {
                        if let Some(s) = session_at_row(&rows, selected_row) {
                            match fork_selected_session(&cfg, s) {
                                Ok(msg) => {
                                    tree_dirty = true;
                                    status_line = msg;
                                }
                                Err(e) => status_line = e,
                            }
                        } else {
                            status_line = "select a session to fork (f)".into();
                        }
                    }
                    DashboardAction::RenameSession => {
                        if let Some(s) = session_at_row(&rows, selected_row) {
                            rename_overlay = Some(RenameState {
                                old_name: s.name.clone(),
                                input: s.name.clone(),
                            });
                        } else {
                            status_line = "select a session to rename (m)".into();
                        }
                    }
                    DashboardAction::ToggleWaitingFilter => {
                        waiting_only = !waiting_only;
                        selected_row = 0;
                        status_line = if waiting_only {
                            format!("filter: waiting for input ({})", cdamux_core::Glyph::NeedsInput.ch())
                        } else {
                            "filter: all sessions".into()
                        };
                    }
                    DashboardAction::FoldAll => {
                        toggle_fold_all(&tree, &mut expanded, group_by);
                    }
                    DashboardAction::CycleGroupBy => {
                        view_group_by = cycle_group_by(view_group_by);
                        // Settings shows the view value as an unsaved edit (`S` keeps it).
                        cfg.sessions.group_by = view_group_by;
                        settings.dirty = true;
                        expanded = default_expanded(
                            &build_project_session_tree_ex(
                                &cfg.projects,
                                cfg.daemon.idle_seconds_for_needs_input,
                                cfg.daemon.working_warn_seconds,
                                view_group_by,
                                &[],
                            ),
                            view_group_by,
                        );
                        selected_row = 0;
                        tree_dirty = true;
                        status_line = format!("group_by: {view_group_by:?} (not saved: S in Settings keeps it)");
                    }
                    DashboardAction::GraphView => {
                        graph_full = true;
                        graph_cursor = None;
                    }
                    DashboardAction::GraphMode => {
                        status_line = if side_tab == SideTab::Graph {
                            graph.toggle_mode().into()
                        } else {
                            "view: open the Graph tab (Tab) or g".into()
                        };
                    }
                    DashboardAction::PinFocus => {
                        status_line = if side_tab == SideTab::Graph {
                            graph.toggle_pin().into()
                        } else {
                            "pin: open the Graph tab (Tab) or g".into()
                        };
                    }
                    DashboardAction::Events => match events_target(&rows, selected_row) {
                        Some((name, agent)) => events_view = Some(load_events(&name, agent.as_deref(), None)),
                        None => status_line = "events: select a session or worker row".into(),
                    },
                    DashboardAction::ToggleHelp => show_help = !show_help,
                    DashboardAction::None => {}
                }
                }
                _ => {}
            }
        }
    }

    drop(terminal);
    drop(_guard);

    if let Some(name) = attach_name {
        return crate::tmux_attach_session_with_mode(&name, Some(cfg.sessions.attach_mode));
    }
    if let Some(name) = review_session {
        return crate::run_review_for_session(&name);
    }
    ExitCode::SUCCESS
}

/// Composer target for the selected row: session name (or worker id), whether Enter
/// should `msg answer`, and the worker agent id when answering.
fn composer_target(rows: &[TreeRow], idx: usize) -> ComposerTarget {
    match rows.get(idx) {
        Some(TreeRow::Session { session, .. }) => (
            Some(session.name.clone()),
            session.pending_ask,
            session.cdamux_id.clone(),
        ),
        Some(TreeRow::Child { row, .. })
            if row.kind == ChildKind::Worker && row.pending_ask =>
        {
            (Some(row.id.clone()), true, row.agent_id.clone())
        }
        _ => (None, false, None),
    }
}

/// `(name, answer?, agent id)`.
type ComposerTarget = (Option<String>, bool, Option<String>);

/// Summary line with today's cost, when anything was spent.
fn with_today(counts: String, today: Option<&str>) -> String {
    let Some(today) = today else { return counts };
    let sep = if counts.is_empty() { "" } else { " · " };
    format!("{counts}{sep}today {today}")
}

/// Name and agent of a row `r` acts on: a session or a worker.
fn events_target(rows: &[TreeRow], idx: usize) -> Option<(String, Option<String>)> {
    match rows.get(idx)? {
        TreeRow::Session { session, .. } => Some((session.name.clone(), session.cdamux_id.clone())),
        TreeRow::Child { row, .. } if row.kind == ChildKind::Worker => {
            Some((format!("#{}", row.id), row.agent_id.clone()))
        }
        _ => None,
    }
}

/// Read once per keypress: the whole log, never on a draw or refresh path.
fn load_events(name: &str, agent: Option<&str>, task: Option<&str>) -> EventsView {
    let events = cdamux_core::log::log_dir().map(|d| cdamux_core::log::read_since(&d, 0)).unwrap_or_default();
    EventsView { title: name.to_string(), lines: event_tail::tail(&events, agent, task, 20) }
}

/// Agent id of the row: what the focus graph is rooted on.
pub(crate) fn agent_at_row(rows: &[TreeRow], idx: usize) -> Option<String> {
    match rows.get(idx)? {
        TreeRow::Session { session, .. } => session.cdamux_id.clone(),
        TreeRow::Child { row, .. } => row.agent_id.clone(),
        _ => None,
    }
}

/// Session to jump to from a node: the one of its agent, else its worker's tmux session
/// or one named like the node, else one of its run.
fn node_session(tree: &ProjectSessionTree, node: &FocusNode, worker: Option<&OrchWorkerStatus>) -> Option<String> {
    let all = || tree.nodes.iter().flat_map(|n| &n.sessions).chain(&tree.global).chain(&tree.unassigned);
    let live = |name: &str| tmux_has_session(name).ok()?.then(|| name.to_string());
    all()
        .find(|s| node.agent.is_some() && s.cdamux_id == node.agent)
        .map(|s| s.name.clone())
        .or_else(|| live(worker?.tmux_session.as_deref()?))
        // A run-file node is `<run>/<node>`.
        .or_else(|| live(node.id.rsplit('/').next()?))
        .or_else(|| all().find(|s| node.run.is_some() && s.run == node.run).map(|s| s.name.clone()))
}

/// Foam document of a node, relative to its repository. `node.card` is a path, or a card
/// id (file name, or the issue number as `watch` claims it) matched as `task_pick` does.
fn card_path(node: &FocusNode, repo: &std::path::Path) -> Option<String> {
    let card = node.card.as_deref()?;
    if card.ends_with(".md") {
        return Some(card.to_string());
    }
    let file = repo.ancestors().find_map(|root| cdamux_core::task_pick::card_file(root, card))?;
    Some(format!("foam/board/{}", file.file_name()?.to_str()?))
}

/// The node's PR, else its issue.
fn node_link(node: &FocusNode, cwd: String) -> Option<OpenTarget> {
    let number = u32::try_from(node.pr.or(node.issue)?).ok()?;
    Some(OpenTarget { cwd, pr: node.pr.is_some(), number, url: None })
}

/// The pending ask of the selected row, for `a`.
fn ask_at_row(rows: &[TreeRow], idx: usize) -> Option<&PendingAsk> {
    match rows.get(idx)? {
        TreeRow::Session { session, .. } => session.ask.as_ref(),
        TreeRow::Child { row, .. } if row.kind == ChildKind::Worker => row.ask.as_ref(),
        _ => None,
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        }
    }

    #[test]
    fn a_targets_the_worker_that_asked_and_nothing_without_an_ask() {
        let rows = crate::test_render::fixture_ask_rows();
        assert_eq!(ask_at_row(&rows, 2).map(|a| a.id.as_str()), Some("m-7"));
        assert_eq!(composer_target(&rows, 2), (Some("7".into()), true, Some("a-7".into())));
        assert_eq!(ask_at_row(&rows, 0), None, "project row");
        assert_eq!(ask_at_row(&rows, 3), None, "session without an ask");
    }

    #[test]
    fn map_quit_and_nav() {
        assert_eq!(map_key_event(key(KeyCode::Char('q'))), DashboardAction::Quit);
        assert_eq!(map_key_event(key(KeyCode::Char('j'))), DashboardAction::SelectNext);
        assert_eq!(map_key_event(key(KeyCode::Enter)), DashboardAction::Attach);
        assert_eq!(map_key_event(key(KeyCode::Right)), DashboardAction::Expand);
        assert_eq!(map_key_event(key(KeyCode::Char(' '))), DashboardAction::FocusComposer);
        assert_eq!(map_key_event(key(KeyCode::Tab)), DashboardAction::CycleSideTab);
    }

    /// `watch` claims a card by its issue number; the file carries a slug.
    #[test]
    fn card_path_finds_the_file_of_an_issue_number() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("foam/board")).unwrap();
        std::fs::write(tmp.path().join("foam/board/ui-graph.md"), "---\ngithub_issue: 1010\n---\n").unwrap();
        let log = [serde_json::json!({"type": "task.create", "data": {"id": "t", "card": "1010"}})];
        let tasks = cdamux_core::task::Tasks::fold(&log);
        let graph = cdamux_core::focus_graph::FocusGraph::build(&tasks, &[], &[]);
        assert_eq!(card_path(&graph.nodes[0], tmp.path()).as_deref(), Some("foam/board/ui-graph.md"));
    }

    #[test]
    fn map_ctrl_r_review() {
        let key = KeyEvent {
            code: KeyCode::Char('r'),
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        };
        assert_eq!(map_key_event(key), DashboardAction::StartReview);
    }

    #[test]
    fn map_waiting_and_help_keys() {
        assert_eq!(
            map_key_event(key(KeyCode::Char('w'))),
            DashboardAction::ToggleWaitingFilter
        );
        assert_eq!(map_key_event(key(KeyCode::Char('F'))), DashboardAction::FoldAll);
        assert_eq!(map_key_event(key(KeyCode::Char('G'))), DashboardAction::CycleGroupBy);
        assert_eq!(map_key_event(key(KeyCode::Char('?'))), DashboardAction::ToggleHelp);
    }
}

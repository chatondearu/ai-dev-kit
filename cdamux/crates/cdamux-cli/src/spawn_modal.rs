//! In-dashboard new session form (PRD-41 phase 3).

use cdamux_core::{
    configured_agent_ids, current_branch, default_agent_name, default_shell_command,
    discover_projects, git_toplevel, list_local_branches, list_tmux_sessions,
    normalize_client_name, preferred_spawn_agent_index, resolve_account, resolve_agent_command,
    resolve_worktree_dest, session_name_for_path, spawn_orchestrator, spawn_tmux_session_ex, unique_session_name,
    with_account, worktree_add_new_branch, Account, Config, OrchNewRequest, PaneLayout, SpawnExtra,
    ORCHESTRATOR_SKILL,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, ListItem, Paragraph, Wrap},
    Frame,
};
use crate::theme;
use crate::widgets::{checkbox, draw_scrolled_list, select, text_field, wheel_step};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathMode {
    Running,
    Discovered,
    Custom,
}

impl PathMode {
    fn next(self) -> Self {
        match self {
            PathMode::Running => PathMode::Discovered,
            PathMode::Discovered => PathMode::Custom,
            PathMode::Custom => PathMode::Running,
        }
    }

    fn label(self) -> &'static str {
        match self {
            PathMode::Running => "running session cwd",
            PathMode::Discovered => "discovered repo",
            PathMode::Custom => "custom path",
        }
    }
}

pub(crate) struct ModalState {
    path_mode: PathMode,
    running: Vec<(String, PathBuf)>,
    discovered: Vec<PathBuf>,
    pick_index: usize,
    list_offset: usize,
    custom_path: String,
    shell_only: bool,
    /// Fleet *orchestrator* role — same path as `cdamux orch new`.
    orchestrator: bool,
    /// Cross-project orchestrator (`cdamux orch new --global`).
    global: bool,
    agent_index: usize,
    agents: Vec<String>,
    /// `[agents.claude.accounts]` labels (PRD-513); the dropdown is hidden when empty.
    accounts: Vec<String>,
    /// 0 = no `--account` (inherit / `default_account`), `n` = `accounts[n - 1]`.
    account_index: usize,
    default_account: Option<String>,
    layout: PaneLayout,
    editing_custom: bool,
    editing_new_branch: bool,
    branches: Vec<String>,
    branch_index: usize,
    worktree_mode: bool,
    new_branch: String,
    message: String,
}

/// Fleet selection the modal opens for: the session to copy and the agents its project uses.
#[derive(Default)]
pub(crate) struct SpawnHint {
    /// Running session to preselect as the path (the selected one, else one of its project).
    pub(crate) session: Option<String>,
    /// Agent of the selected (live or dormant) session.
    pub(crate) agent: Option<String>,
    /// Agents of the project's sessions, tree order.
    pub(crate) project_agents: Vec<String>,
}

/// Index in `ids` of the agent a new session should default to: the selected session's,
/// else the most used in its project (first seen wins a tie); `None` when neither is configured.
pub(crate) fn hinted_agent_index(hint: &SpawnHint, ids: &[String]) -> Option<usize> {
    let pos = |a: &str| ids.iter().position(|id| id == a);
    if let Some(i) = hint.agent.as_deref().and_then(pos) {
        return Some(i);
    }
    let mut best: Option<(usize, usize)> = None; // (count, id index)
    for a in &hint.project_agents {
        let Some(i) = pos(a) else { continue };
        let n = hint.project_agents.iter().filter(|b| *b == a).count();
        if best.is_none_or(|(m, _)| n > m) {
            best = Some((n, i));
        }
    }
    best.map(|(_, i)| i)
}

impl ModalState {
    pub(crate) fn new(cfg: &Config, hint: &SpawnHint) -> Self {
        let running: Vec<(String, PathBuf)> = list_tmux_sessions()
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.path.is_empty())
            .map(|s| (s.name, PathBuf::from(s.path)))
            .collect();
        let discovered = discover_projects(&cfg.projects)
            .into_iter()
            .map(|p| p.path)
            .collect();
        let agents = configured_agent_ids(&cfg.agents);
        let agent_index = hinted_agent_index(hint, &agents)
            .unwrap_or_else(|| preferred_spawn_agent_index(&cfg.agents, &agents));
        let pick_index = hint
            .session
            .as_deref()
            .and_then(|h| running.iter().position(|(name, _)| name == h))
            .unwrap_or(0);
        let mut state = Self {
            path_mode: if running.is_empty() {
                PathMode::Discovered
            } else {
                PathMode::Running
            },
            running,
            discovered,
            pick_index,
            list_offset: 0,
            custom_path: String::new(),
            shell_only: false,
            orchestrator: false,
            global: false,
            agent_index,
            agents,
            accounts: cfg
                .agents
                .claude
                .as_ref()
                .map(|e| e.accounts.keys().cloned().collect())
                .unwrap_or_default(),
            account_index: 0,
            default_account: cfg.agents.claude.as_ref().and_then(|e| e.default_account.clone()),
            layout: PaneLayout::Single,
            editing_custom: false,
            editing_new_branch: false,
            branches: Vec::new(),
            branch_index: 0,
            worktree_mode: false,
            new_branch: String::new(),
            message: String::new(),
        };
        state.sync_git_fields();
        state
    }

    /// The dropdown only applies to a plain Claude session: accounts are Claude-only and an
    /// orchestrator or a shell spawn does not take `--account`.
    fn account_applies(&self) -> bool {
        !self.accounts.is_empty()
            && !self.shell_only
            && !self.orchestrator
            && self.agents.get(self.agent_index).is_some_and(|a| normalize_client_name(a) == "claude")
    }

    /// The `--account` the spawn passes: `None` keeps the default resolution.
    fn account_flag(&self) -> Option<&str> {
        let i = self.account_index.checked_sub(1)?;
        self.accounts.get(i).map(String::as_str).filter(|_| self.account_applies())
    }

    fn account_label(&self) -> String {
        match (self.account_flag(), &self.default_account) {
            (Some(a), _) => a.to_string(),
            (None, Some(d)) => format!("default ({d})"),
            (None, None) => "default".to_string(),
        }
    }

    pub(crate) fn sync_git_fields(&mut self) {
        self.branches.clear();
        self.branch_index = 0;
        if let Some(path) = self.resolved_path() {
            let repo = git_toplevel(&path).unwrap_or(path);
            self.branches = list_local_branches(&repo);
            if let Some(head) = current_branch(&repo) {
                if let Some(i) = self.branches.iter().position(|b| b == &head) {
                    self.branch_index = i;
                }
            }
            if self.new_branch.is_empty() && !self.branches.is_empty() {
                let base = self
                    .branches
                    .get(self.branch_index)
                    .map(|s| s.as_str())
                    .unwrap_or("branch");
                self.new_branch = format!("{base}-wt");
            }
        }
    }

    fn list_len(&self) -> usize {
        match self.path_mode {
            PathMode::Running => self.running.len(),
            PathMode::Discovered => self.discovered.len(),
            PathMode::Custom => 0,
        }
    }

    /// Mouse wheel: move the pick by `delta` rows (clamped), like j/k.
    pub(crate) fn scroll_pick(&mut self, delta: isize) {
        if self.editing_custom || self.editing_new_branch {
            return;
        }
        let next = wheel_step(self.pick_index, delta, self.list_len());
        if next != self.pick_index {
            self.pick_index = next;
            self.sync_git_fields();
        }
    }

    fn resolved_path(&self) -> Option<PathBuf> {
        match self.path_mode {
            PathMode::Running => self
                .running
                .get(self.pick_index)
                .map(|(_, p)| p.clone()),
            PathMode::Discovered => self.discovered.get(self.pick_index).cloned(),
            PathMode::Custom => {
                let t = self.custom_path.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(t))
                }
            }
        }
    }

    fn cycle_layout(&mut self) {
        self.layout = match self.layout {
            PaneLayout::Single => PaneLayout::Horizontal,
            PaneLayout::Horizontal => PaneLayout::Vertical,
            PaneLayout::Vertical => PaneLayout::Single,
        };
    }

    fn layout_label(&self) -> &'static str {
        match self.layout {
            PaneLayout::Single => "single",
            PaneLayout::Horizontal => "split horizontal",
            PaneLayout::Vertical => "split vertical",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SpawnModalAction {
    Continue,
    DismissCancel,
    /// Created `session`; the caller switches the client to it.
    DismissDone { status: String, session: String },
}

pub(crate) fn on_key(cfg: &Config, state: &mut ModalState, key: KeyEvent) -> SpawnModalAction {
    if state.editing_new_branch {
        if key.code == KeyCode::Esc {
            state.editing_new_branch = false;
            return SpawnModalAction::Continue;
        }
        if key.code == KeyCode::Enter {
            state.editing_new_branch = false;
            return SpawnModalAction::Continue;
        }
        if key.code == KeyCode::Backspace {
            state.new_branch.pop();
            return SpawnModalAction::Continue;
        }
        if let KeyCode::Char(c) = key.code {
            if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
                state.new_branch.push(c);
            }
        }
        return SpawnModalAction::Continue;
    }

    if state.editing_custom {
        if key.code == KeyCode::Esc {
            state.editing_custom = false;
            return SpawnModalAction::Continue;
        }
        if key.code == KeyCode::Enter {
            state.editing_custom = false;
            return SpawnModalAction::Continue;
        }
        if key.code == KeyCode::Backspace {
            state.custom_path.pop();
            return SpawnModalAction::Continue;
        }
        if let KeyCode::Char(c) = key.code {
            if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
                state.custom_path.push(c);
            }
        }
        return SpawnModalAction::Continue;
    }

    match key.code {
        KeyCode::Esc => SpawnModalAction::DismissCancel,
        KeyCode::Tab => {
            state.path_mode = state.path_mode.next();
            state.pick_index = 0;
            state.sync_git_fields();
            SpawnModalAction::Continue
        }
        KeyCode::Char('b') if key.modifiers.is_empty() && !state.branches.is_empty() => {
            state.branch_index = (state.branch_index + 1) % state.branches.len();
            SpawnModalAction::Continue
        }
        KeyCode::Char('w') if key.modifiers.is_empty() => {
            state.worktree_mode = !state.worktree_mode;
            SpawnModalAction::Continue
        }
        KeyCode::Char('g')
            if key.modifiers.is_empty() && state.worktree_mode && !state.orchestrator =>
        {
            state.editing_new_branch = true;
            SpawnModalAction::Continue
        }
        KeyCode::Char('s') if key.modifiers.is_empty() => {
            state.shell_only = !state.shell_only;
            if state.shell_only {
                state.orchestrator = false;
                state.global = false;
            }
            SpawnModalAction::Continue
        }
        KeyCode::Char('o') if key.modifiers.is_empty() => {
            state.orchestrator = !state.orchestrator;
            if state.orchestrator {
                state.shell_only = false;
                state.layout = PaneLayout::Single;
            } else {
                state.global = false;
            }
            SpawnModalAction::Continue
        }
        KeyCode::Char('g') if key.modifiers.is_empty() && state.orchestrator => {
            state.global = !state.global;
            SpawnModalAction::Continue
        }
        KeyCode::Char('a') if key.modifiers.is_empty() && !state.shell_only => {
            if !state.agents.is_empty() {
                state.agent_index = (state.agent_index + 1) % state.agents.len();
            }
            SpawnModalAction::Continue
        }
        KeyCode::Char('A') if state.account_applies() => {
            state.account_index = (state.account_index + 1) % (state.accounts.len() + 1);
            SpawnModalAction::Continue
        }
        KeyCode::Char('p') if key.modifiers.is_empty() && !state.orchestrator => {
            state.cycle_layout();
            SpawnModalAction::Continue
        }
        KeyCode::Char('c') if key.modifiers.is_empty() && state.path_mode == PathMode::Custom => {
            state.editing_custom = true;
            SpawnModalAction::Continue
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if state.list_len() > 0 {
                state.pick_index = (state.pick_index + 1) % state.list_len();
                state.sync_git_fields();
            }
            SpawnModalAction::Continue
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if state.list_len() > 0 {
                state.pick_index = (state.pick_index + state.list_len() - 1) % state.list_len();
                state.sync_git_fields();
            }
            SpawnModalAction::Continue
        }
        KeyCode::Enter => {
            if state.orchestrator && state.global {
                match execute_spawn(cfg, state, PathBuf::from("."), false) {
                    Ok((status, session)) => SpawnModalAction::DismissDone { status, session },
                    Err(e) => {
                        state.message = e;
                        SpawnModalAction::Continue
                    }
                }
            } else if let Some(path) = state.resolved_path() {
                match execute_spawn(cfg, state, path, false) {
                    Ok((status, session)) => SpawnModalAction::DismissDone { status, session },
                    Err(e) => {
                        state.message = e;
                        SpawnModalAction::Continue
                    }
                }
            } else {
                state.message = "pick a path".into();
                SpawnModalAction::Continue
            }
        }
        _ => SpawnModalAction::Continue,
    }
}

/// The command to run and the account it runs under (`None` for a shell).
fn spawn_command(cfg: &Config, state: &ModalState) -> Result<(String, Option<Account>), String> {
    if state.shell_only {
        return Ok((default_shell_command(), None));
    }
    let agent = state
        .agents
        .get(state.agent_index)
        .cloned()
        .unwrap_or_else(|| default_agent_name(&cfg.agents));
    let command = resolve_agent_command(&cfg.agents, &agent).map_err(|e| e.to_string())?;
    // Same resolution as `cdamux spawn --account`: the pick, else `default_account`.
    let account = resolve_account(&cfg.agents, &agent, state.account_flag(), None)?;
    Ok((with_account(&command, account.as_ref()), account))
}

fn execute_spawn(
    cfg: &Config,
    state: &ModalState,
    path: PathBuf,
    switch_to_session: bool,
) -> Result<(String, String), String> {
    let spawn_path = if state.worktree_mode {
        let root = cfg
            .worktrees
            .root
            .as_ref()
            .ok_or_else(|| "worktree mode requires [worktrees].root in config".to_string())?;
        let repo = git_toplevel(&path)
            .ok_or_else(|| "selected path is not inside a git repository".to_string())?;
        let base = state
            .branches
            .get(state.branch_index)
            .map(|s| s.as_str())
            .ok_or_else(|| "pick a base branch (b)".to_string())?;
        let new_branch = state.new_branch.trim();
        if new_branch.is_empty() {
            return Err("set new branch name (g)".into());
        }
        let dest = resolve_worktree_dest(root, new_branch);
        worktree_add_new_branch(&repo, &dest, new_branch, base)
            .map_err(|e| e.to_string())?;
        dest
    } else {
        path
    };

    if state.orchestrator {
        let agent = state.agents.get(state.agent_index).map(|s| s.as_str());
        let r = spawn_orchestrator(OrchNewRequest {
            path: &spawn_path,
            agent,
            agents: &cfg.agents,
            switch_to_session,
            global: state.global,
            parent_agent_id: None,
            launch: None,
        })
        .map_err(|e| e.to_string())?;
        let verb = if r.reused { "reusing" } else { "spawned" };
        return Ok((
            format!(
                "{verb} orchestrator '{}' id={} run={} skill={}{}",
                r.host,
                r.agent_id,
                r.run,
                ORCHESTRATOR_SKILL,
                if r.reused {
                    String::new()
                } else {
                    r.outcome.note()
                }
            ),
            r.host,
        ));
    }

    let (command, account) = spawn_command(cfg, state)?;

    let session_name = unique_session_name(&session_name_for_path(&spawn_path));
    let agent_label: Option<&str> = if state.shell_only {
        Some("shell")
    } else {
        state.agents.get(state.agent_index).map(|s| s.as_str())
    };

    match spawn_tmux_session_ex(
        &session_name,
        &spawn_path,
        &command,
        state.layout,
        switch_to_session,
        agent_label,
        None,
        SpawnExtra { account: account.as_ref().map(|a| a.label.as_str()), ..Default::default() },
    ) {
        Ok(o) => Ok((
            format!(
                "spawned '{}' in {} ({}){}",
                session_name,
                spawn_path.display(),
                state.layout_label(),
                o.note()
            ),
            session_name,
        )),
        Err(e) => Err(e.to_string()),
    }
}

/// Opaque scrim over the dashboard (call before `draw_modal`).
pub(crate) fn draw_overlay_scrim(f: &mut Frame) {
    f.render_widget(
        Block::default().style(Style::default().bg(theme::scrim())),
        f.area(),
    );
}

pub(crate) fn draw_modal(f: &mut Frame, state: &mut ModalState) {
    let full = f.area();
    // Small terminals: give the modal nearly all the room so no option line is squeezed out.
    let area = centered_rect(
        if full.width < 100 { 90 } else { 70 },
        if full.height < 30 { 90 } else { 70 },
        full,
    );
    let block = Block::default()
        .title(" New session ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::accent()))
        .style(Style::default().bg(theme::modal_bg()).fg(theme::text()));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let fill = Block::default().style(Style::default().bg(theme::modal_bg()));
    f.render_widget(fill, inner);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(6),
            Constraint::Length(3),
            Constraint::Length(5),
            Constraint::Length(2),
        ])
        .split(inner);

    let mode_line = Line::from(vec![
        Span::raw("Path source: "),
        Span::styled(
            select(state.path_mode.label()),
            Style::default()
                .fg(theme::warn())
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  (Tab cycle)"),
    ]);
    f.render_widget(
        Paragraph::new(mode_line).style(Style::default().bg(theme::modal_bg()).fg(theme::text())),
        chunks[0],
    );

    let modal_style = Style::default().bg(theme::modal_bg()).fg(theme::text());
    let mark = |i: usize| if i == state.pick_index { cdamux_core::Glyph::Pointer.ch() } else { ' ' };
    let items: Vec<ListItem> = match state.path_mode {
        PathMode::Running => state
            .running
            .iter()
            .enumerate()
            .map(|(i, (name, p))| ListItem::new(format!("{} {}  {}", mark(i), name, p.display())))
            .collect(),
        PathMode::Discovered => state
            .discovered
            .iter()
            .enumerate()
            .map(|(i, p)| ListItem::new(format!("{} {}", mark(i), p.display())))
            .collect(),
        PathMode::Custom => Vec::new(),
    };
    if items.is_empty() {
        let list_body = match state.path_mode {
            PathMode::Running => Text::raw("(no sessions with cwd)"),
            PathMode::Discovered => Text::raw("(no discovered repos)"),
            PathMode::Custom => {
                let path_val = if state.custom_path.is_empty() && !state.editing_custom {
                    "<empty>"
                } else {
                    state.custom_path.as_str()
                };
                let avail = chunks[1].width.saturating_sub(7) as usize;
                let mut lines = vec![Line::from(vec![
                    Span::raw("path: "),
                    text_field(path_val, state.editing_custom, avail),
                ])];
                if !state.editing_custom {
                    lines.push(Line::from("(c) edit custom path"));
                }
                Text::from(lines)
            }
        };
        f.render_widget(Paragraph::new(list_body).style(modal_style), chunks[1]);
    } else {
        let selected = state.pick_index;
        draw_scrolled_list(
            f,
            chunks[1],
            List::new(items).style(modal_style),
            selected,
            &mut state.list_offset,
            false,
        );
    }

    let git_line = if state.branches.is_empty() {
        Line::from("git: (no repo at path)")
    } else {
        let base = state
            .branches
            .get(state.branch_index)
            .map(|s| s.as_str())
            .unwrap_or("?");
        let avail = chunks[2].width.saturating_sub(12) as usize;
        if state.worktree_mode {
            let branch_val = if state.new_branch.is_empty() && !state.editing_new_branch {
                "<empty>"
            } else {
                state.new_branch.as_str()
            };
            Line::from(vec![
                Span::raw(format!("worktree: {}  base: {}  new: ", checkbox(true), select(base))),
                text_field(branch_val, state.editing_new_branch, avail.min(16)),
                Span::raw("  (g edit, w)"),
            ])
        } else {
            Line::from(format!(
                "branch: {} (b)  worktree: {} (w)",
                select(base),
                checkbox(false)
            ))
        }
    };
    f.render_widget(
        Paragraph::new(git_line)
            .style(Style::default().bg(theme::modal_bg()).fg(theme::text()))
            .wrap(Wrap { trim: true }),
        chunks[2],
    );

    let opts = {
        let layout = select(state.layout_label());
        let shell = checkbox(state.shell_only);
        let orch = checkbox(state.orchestrator);
        if state.shell_only {
            Text::from(vec![
                Line::from(format!("shell only: {shell} (bash in primary pane)")),
                Line::from(format!("orchestrator: {orch}  (o)  |  layout: {layout}  (p)")),
                Line::from("secondary pane: shell when split"),
            ])
        } else {
            let a = state
                .agents
                .get(state.agent_index)
                .map(|s| s.as_str())
                .unwrap_or("?");
            let global = checkbox(state.global);
            let layout_line = if state.orchestrator {
                format!("layout: single (ignored for orch)")
            } else {
                format!("layout: {layout}  (p cycle)")
            };
            let mut lines = vec![
                Line::from(format!(
                    "agent: {}  (a)  |  shell: {}  (s)  |  orchestrator: {}  (o)",
                    select(a),
                    shell,
                    orch
                )),
                Line::from(if state.orchestrator {
                    format!("global: {global}  (g)  |  {layout_line}")
                } else {
                    layout_line
                }),
                Line::from(if state.orchestrator && state.global {
                    format!("role=orchestrator scope=global {} `cdamux orch new --global`", cdamux_core::Glyph::Arrow.ch())
                } else if state.orchestrator {
                    format!("role=orchestrator {} same as `cdamux orch new` + skill cda-orchestrator", cdamux_core::Glyph::Arrow.ch())
                } else {
                    "secondary pane: shell when split".to_string()
                }),
            ];
            if state.account_applies() {
                lines.push(Line::from(format!("account: {}  (A)", select(&state.account_label()))));
            }
            Text::from(lines)
        }
    };
    f.render_widget(
        Paragraph::new(opts)
            .style(Style::default().bg(theme::modal_bg()).fg(theme::text()))
            .wrap(Wrap { trim: true }),
        chunks[3],
    );

    let help = if state.message.is_empty() {
        if state.orchestrator {
            "Enter create · Esc cancel · j/k pick · Tab mode · b branch · w worktree · s shell · o orch · g global · a agent"
        } else {
            "Enter create · Esc cancel · j/k pick · Tab mode · b branch · w worktree · s shell · o orch · a agent · p layout"
        }
    } else {
        state.message.as_str()
    };
    f.render_widget(
        Paragraph::new(help)
            .style(Style::default().bg(theme::modal_bg()).fg(theme::text()))
            .wrap(Wrap { trim: true }),
        chunks[4],
    );
}

pub(crate) fn centered_rect(percent_x: u16, percent_y: u16, r: ratatui::layout::Rect) -> ratatui::layout::Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

/// Offline constructor for tests: no tmux, no discovery, no git lookups.
#[cfg(test)]
impl ModalState {
    pub(crate) fn fixture(discovered: Vec<PathBuf>, agents: Vec<String>) -> Self {
        Self {
            path_mode: PathMode::Discovered,
            running: Vec::new(),
            discovered,
            pick_index: 0,
            list_offset: 0,
            custom_path: String::new(),
            shell_only: false,
            orchestrator: false,
            global: false,
            agent_index: 0,
            agents,
            accounts: Vec::new(),
            account_index: 0,
            default_account: None,
            layout: PaneLayout::Single,
            editing_custom: false,
            editing_new_branch: false,
            branches: Vec::new(),
            branch_index: 0,
            worktree_mode: false,
            new_branch: String::new(),
            message: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modal(discovered: Vec<PathBuf>) -> ModalState {
        ModalState::fixture(discovered, Vec::new())
    }

    fn rendered(term: &ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
        crate::test_render::buffer_lines(term)
    }

    #[test]
    fn modal_list_follows_pick() {
        // Paths that do not exist: sync_git_fields finds no repo and stays offline.
        let paths = (0..30).map(|i| PathBuf::from(format!("/nonexistent/p{i:02}"))).collect();
        let mut state = modal(paths);
        // 80x34 leaves a 10-row path list inside the modal.
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 34)).unwrap();
        state.pick_index = 25;
        term.draw(|f| draw_modal(f, &mut state)).unwrap();
        let lines = rendered(&term);
        assert!(lines.iter().any(|l| l.contains("› /nonexistent/p25")));
        assert!(!lines.iter().any(|l| l.contains("/nonexistent/p00")));
        assert_eq!(lines.iter().filter(|l| l.contains("/nonexistent/p")).count(), 10);
        assert!(lines.iter().any(|l| l.contains('█')), "scrollbar thumb expected");

        // Wheel moves the pick by 3, clamped to the list.
        state.scroll_pick(3);
        assert_eq!(state.pick_index, 28);
        state.scroll_pick(3);
        assert_eq!(state.pick_index, 29);
        state.scroll_pick(-3);
        assert_eq!(state.pick_index, 26);
        term.draw(|f| draw_modal(f, &mut state)).unwrap();
        assert!(rendered(&term).iter().any(|l| l.contains("› /nonexistent/p26")));
    }

    #[test]
    fn agent_hint_prefers_selected_then_most_used_in_project() {
        let ids: Vec<String> = ["claude", "cursor", "codex"].map(String::from).to_vec();
        let hint = |agent: Option<&str>, project: &[&str]| SpawnHint {
            session: None,
            agent: agent.map(String::from),
            project_agents: project.iter().map(|s| s.to_string()).collect(),
        };
        // Selected session wins over the project majority.
        assert_eq!(hinted_agent_index(&hint(Some("codex"), &["cursor", "cursor"]), &ids), Some(2));
        // Unknown selected agent ("—", "shell"): most used configured agent of the project.
        assert_eq!(hinted_agent_index(&hint(Some("—"), &["claude", "cursor", "—", "cursor"]), &ids), Some(1));
        // Tie: first seen.
        assert_eq!(hinted_agent_index(&hint(None, &["codex", "claude"]), &ids), Some(2));
        // Nothing known: caller falls back to the config default.
        assert_eq!(hinted_agent_index(&hint(None, &["shell"]), &ids), None);
        assert_eq!(hinted_agent_index(&SpawnHint::default(), &ids), None);
    }

    #[test]
    fn modal_short_list_has_no_scrollbar() {
        let mut state = modal((0..5).map(|i| PathBuf::from(format!("/nonexistent/p{i}"))).collect());
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 34)).unwrap();
        term.draw(|f| draw_modal(f, &mut state)).unwrap();
        assert!(!rendered(&term).iter().any(|l| l.contains('█') || l.contains('║')));
    }

    #[test]
    fn orchestrator_role_toggles_off_shell() {
        let cfg = Config::default();
        let mut state = ModalState::fixture(vec![PathBuf::from("/nonexistent/p0")], vec!["claude".into()]);
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert!(!state.orchestrator);
        assert_eq!(on_key(&cfg, &mut state, key('o')), SpawnModalAction::Continue);
        assert!(state.orchestrator);
        assert!(!state.shell_only);
        assert_eq!(on_key(&cfg, &mut state, key('s')), SpawnModalAction::Continue);
        assert!(state.shell_only);
        assert!(!state.orchestrator);
        assert_eq!(on_key(&cfg, &mut state, key('o')), SpawnModalAction::Continue);
        assert!(state.orchestrator);
        assert!(!state.shell_only);
        term_shows_orch_hint(&mut state);
    }

    #[test]
    fn orchestrator_role_ignores_layout_cycle() {
        let cfg = Config::default();
        let mut state = ModalState::fixture(vec![PathBuf::from("/nonexistent/p0")], vec!["claude".into()]);
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(on_key(&cfg, &mut state, key('p')), SpawnModalAction::Continue);
        assert_ne!(state.layout, PaneLayout::Single);
        assert_eq!(on_key(&cfg, &mut state, key('o')), SpawnModalAction::Continue);
        assert!(state.orchestrator);
        assert_eq!(state.layout, PaneLayout::Single);
        assert_eq!(on_key(&cfg, &mut state, key('p')), SpawnModalAction::Continue);
        assert_eq!(state.layout, PaneLayout::Single);
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 34)).unwrap();
        term.draw(|f| draw_modal(f, &mut state)).unwrap();
        let lines = rendered(&term);
        assert!(
            lines.iter().any(|l| l.contains("layout ignored") || l.contains("ignored for orch")),
            "{lines:?}"
        );
    }

    #[test]
    fn account_dropdown_hidden_without_accounts_and_feeds_the_flag() {
        let cfg = Config::default();
        let mut state = ModalState::fixture(vec![PathBuf::from("/nonexistent/p0")], vec!["claude".into(), "cursor".into()]);
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 34)).unwrap();
        let shown = |state: &mut ModalState, term: &mut ratatui::Terminal<ratatui::backend::TestBackend>| {
            term.draw(|f| draw_modal(f, state)).unwrap();
            rendered(term).iter().any(|l| l.contains("account:"))
        };
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT);

        // No accounts configured: no line, `A` does nothing, no flag.
        assert!(!shown(&mut state, &mut term));
        on_key(&cfg, &mut state, key('A'));
        assert_eq!((state.account_index, state.account_flag()), (0, None));

        // Accounts configured: default first, then each label, then back to default.
        state.accounts = vec!["perso".into(), "work".into()];
        state.default_account = Some("work".into());
        assert!(shown(&mut state, &mut term));
        assert_eq!(state.account_label(), "default (work)");
        on_key(&cfg, &mut state, key('A'));
        assert_eq!(state.account_flag(), Some("perso"));
        on_key(&cfg, &mut state, key('A'));
        assert_eq!(state.account_flag(), Some("work"));
        on_key(&cfg, &mut state, key('A'));
        assert_eq!(state.account_flag(), None);

        // Accounts are Claude-only: another agent, a shell or an orchestrator hides the line
        // and drops the flag.
        state.account_index = 1;
        state.agent_index = 1;
        assert!(!shown(&mut state, &mut term));
        assert_eq!(state.account_flag(), None);
        state.agent_index = 0;
        state.shell_only = true;
        assert_eq!(state.account_flag(), None);
    }

    #[test]
    fn the_modal_pick_reaches_the_spawn_command_and_account() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.agents.claude = Some(cdamux_core::AgentEntry {
            accounts: [("perso".to_string(), dir.path().display().to_string())].into(),
            ..Default::default()
        });
        let mut state = ModalState::fixture(vec![PathBuf::from("/nonexistent/p0")], vec!["claude".into()]);
        state.accounts = vec!["perso".into()];

        // No pick and no default: today's command, no account.
        let (command, account) = spawn_command(&cfg, &state).unwrap();
        assert!(account.is_none() && !command.contains("CLAUDE_CONFIG_DIR"));

        // The pick wraps the command and names the account that `SpawnExtra` records.
        state.account_index = 1;
        let (command, account) = spawn_command(&cfg, &state).unwrap();
        assert_eq!(account.map(|a| a.label), Some("perso".to_string()));
        assert!(command.starts_with("env CLAUDE_CONFIG_DIR="), "{command}");

        // A shell never takes an account.
        state.shell_only = true;
        assert!(spawn_command(&cfg, &state).unwrap().1.is_none());
    }

    fn term_shows_orch_hint(state: &mut ModalState) {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 34)).unwrap();
        term.draw(|f| draw_modal(f, state)).unwrap();
        let lines = rendered(&term);
        assert!(
            lines.iter().any(|l| l.contains("orchestrator") && l.contains("[x]")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("cdamux orch new")),
            "{lines:?}"
        );
    }
}

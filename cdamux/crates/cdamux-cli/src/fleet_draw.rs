//! Drawing code for the fleet dashboard: tabs, tree column, sidecar and overlays.

use crate::app_tabs::{draw_tab_bar, help_for_tab, AppTab};
use crate::fleet_tree::TreeRow;
use crate::graph_view::{draw_graph_panel, draw_graph_screen, graph_footer, GraphScene};
use crate::refresh::Marks;
use crate::keymap::{fit_footer, fleet_help_groups, fleet_help_text, HELP_LEFT, HELP_RIGHT};
use crate::link_ui::{record, RowLink};
use crate::settings_form::{draw_settings, SettingsForm};
use crate::theme;
use crate::widgets::{draw_scrollbar, draw_text_modal, text_field, text_modal_inner_width};
use ansi_to_tui::IntoText as _;
use cdamux_core::event_tail::EventLine;
use cdamux_core::{
    set_ascii_icons, state_icon, AgentLinks, CheckState, ChildKind, Config, EnrichedSession, Glyph,
    GroupBy, NodeState, PendingAsk, SessionChrome, SessionState,
};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

pub(crate) const COMPOSER_LABEL: &str = "send";
pub(crate) const COMPOSER_ANSWER_LABEL: &str = "answer";

/// Unread badge of session and worker rows (`✉N`).
fn inbox_badge_span(unread: usize) -> Option<Span<'static>> {
    (unread > 0).then(|| {
        Span::styled(format!("{}{unread} ", Glyph::Inbox.ch()), Style::default().fg(theme::accent()))
    })
}

/// `45s`, `4m`, `2h`, `3d`.
pub(crate) fn age_label(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86400),
    }
}

/// Push the row name, then the filled ask badge. With an ask, the name is cut so that the
/// badge stays inside `width`; everything after it (PR, path) is cut first.
fn push_name_and_ask(
    spans: &mut Vec<Span<'static>>,
    name: String,
    pad: &str,
    pending_ask: bool,
    ask: Option<&PendingAsk>,
    width: u16,
) {
    let bold = Style::default().fg(theme::text()).add_modifier(Modifier::BOLD);
    if !pending_ask {
        spans.push(Span::styled(format!("{name}{pad}"), bold));
        return;
    }
    let age = ask.map(|a| format!(" {}", age_label(a.age_secs))).unwrap_or_default();
    // The badge brings its own spacing.
    let name = name.trim_end().to_string();
    let badge = theme::badge(&format!("{} ask{age}", Glyph::NeedsInput.ch()), theme::warn(), true);
    // 2 columns of highlight symbol before the row.
    let used = 2 + spans.iter().map(Span::width).sum::<usize>() + badge.width();
    let room = (width as usize).saturating_sub(used);
    let name = if name.chars().count() > room {
        let cut: String = name.chars().take(room.saturating_sub(1)).collect();
        format!("{cut}{}", Glyph::Pending.ch())
    } else {
        name
    };
    spans.push(Span::styled(name, bold));
    spans.push(badge);
}

pub(crate) fn session_row_icon(session: &EnrichedSession) -> char {
    if session.role.as_deref() == Some("orchestrator") {
        Glyph::Orch.ch()
    } else {
        state_icon(session.state)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FocusArea {
    Tree,
    Composer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SideTab {
    Preview,
    Graph,
}

/// Strip order; drawing and click hit-testing both walk it.
const SIDE_TABS: [SideTab; 2] = [SideTab::Preview, SideTab::Graph];
const SIDE_TAB_SEP: &str = "·";

impl SideTab {
    pub(crate) fn next(self) -> Self {
        match self {
            SideTab::Preview => SideTab::Graph,
            SideTab::Graph => SideTab::Preview,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            SideTab::Preview => "Preview",
            SideTab::Graph => "Graph",
        }
    }
}

/// The side tab whose label (with its padding) is under a click on the `strip` row.
pub(crate) fn side_tab_at(strip: ratatui::layout::Rect, column: u16, row: u16) -> Option<SideTab> {
    if row < strip.y || row >= strip.bottom() || column >= strip.right() {
        return None;
    }
    let mut x = strip.x;
    for tab in SIDE_TABS {
        let width = tab.label().len() as u16 + 2;
        if column >= x && column < x + width {
            return Some(tab);
        }
        x += width + SIDE_TAB_SEP.chars().count() as u16;
    }
    None
}

pub(crate) struct RenameState {
    pub(crate) old_name: String,
    pub(crate) input: String,
}

/// Rename uses the shared 5-row text modal so its hint line survives short terminals.
pub(crate) fn draw_rename_modal(f: &mut Frame, state: &RenameState) {
    let inner_w = text_modal_inner_width(f.area());
    let body = Text::from(vec![
        Line::from(format!("from: {}", state.old_name)),
        Line::from(vec![
            Span::raw("new name: "),
            text_field(&state.input, true, inner_w.saturating_sub(10)),
        ]),
        Line::from("Enter save · Esc cancel"),
    ]);
    draw_text_modal(f, f.area(), " Rename session ".into(), body);
}

/// `scroll_from_bottom`: 0 = tail of capture; higher = scroll up into older lines.
/// `viewport_lines`: visible rows in the sidecar (show the newest lines that fit).
pub(crate) fn preview_display_lines(
    raw: &str,
    scroll_from_bottom: usize,
    viewport_lines: u16,
) -> Vec<Line<'_>> {
    let text: Text = raw
        .into_text()
        .unwrap_or_else(|_| Text::raw(raw));
    let window = viewport_lines.max(1) as usize;
    let end = text.lines.len().saturating_sub(scroll_from_bottom);
    let start = end.saturating_sub(window);
    if start >= end {
        return Vec::new();
    }
    text.lines[start..end].to_vec()
}

/// The preview body as drawn in `area`: wrapped, newest line at the bottom.
fn preview_paragraph(raw: &str, scroll: usize, area: ratatui::layout::Rect) -> Paragraph<'_> {
    let para = Paragraph::new(preview_display_lines(raw, scroll, area.height))
        .wrap(Wrap { trim: false });
    // Wrapped lines take more rows than the window holds: keep the newest at the bottom.
    let overflow = para.line_count(area.width).saturating_sub(area.height as usize);
    para.scroll((overflow as u16, 0))
}

/// The preview row under a click, and the byte offset of the clicked column in it.
pub(crate) fn preview_row_at(
    raw: &str,
    scroll: usize,
    area: ratatui::layout::Rect,
    column: u16,
    row: u16,
) -> Option<(String, usize)> {
    if !area.contains((column, row).into()) {
        return None;
    }
    let mut buf = ratatui::buffer::Buffer::empty(area);
    ratatui::widgets::Widget::render(preview_paragraph(raw, scroll, area), area, &mut buf);
    let (mut line, mut at) = (String::new(), 0);
    for x in area.x..area.right() {
        if x == column {
            at = line.len();
        }
        line.push_str(buf[(x, row)].symbol());
    }
    Some((line, at))
}

/// Preview scroll: `delta` > 0 goes up into older lines; clamped so the top of
/// the capture is the furthest you can go (`total` lines, `view` visible rows).
pub(crate) fn scroll_preview(cur: usize, delta: isize, total: usize, view: u16) -> usize {
    cur.saturating_add_signed(delta).min(total.saturating_sub(view as usize))
}

fn pr_state_color(state: Option<&str>) -> Color {
    match state {
        Some("MERGED") => node_state_color(NodeState::Done),
        Some("CLOSED") => theme::muted(),
        _ => theme::ok(),
    }
}

/// Fleet row badges (`PR#12`, `#7`), each clickable when its URL is known. The issue falls
/// back to the one parsed from the branch name.
fn link_badges(links: &AgentLinks, branch_issue: Option<u32>) -> Vec<(String, Option<String>, Color)> {
    let mut out = Vec::new();
    if let Some(pr) = &links.pr {
        let (mark, color) = match pr.checks {
            Some(CheckState::Green) => (Some(Glyph::Done), pr_state_color(pr.state.as_deref())),
            Some(CheckState::Red) => (Some(Glyph::Error), theme::bad()),
            Some(CheckState::Pending) => (Some(Glyph::Pending), theme::warn()),
            None => (None, pr_state_color(pr.state.as_deref())),
        };
        // A merged or closed PR keeps its own colour; the mark still shows.
        let color = match pr.state.as_deref() {
            Some("MERGED" | "CLOSED") => pr_state_color(pr.state.as_deref()),
            _ => color,
        };
        let mark = mark.map(|g| format!(" {}", g.ch())).unwrap_or_default();
        out.push((format!("PR#{}{mark}", pr.number), pr.url.clone(), color));
    }
    let issue = links.issue.as_ref();
    if let Some(n) = issue.map(|i| i.number).or(branch_issue) {
        out.push((format!("#{n}"), issue.and_then(|i| i.url.clone()), theme::accent()));
    }
    out
}

/// Push each badge as a span (two trailing spaces) and note where it starts.
fn push_badges(
    spans: &mut Vec<Span<'static>>,
    row_links: &mut Vec<RowLink>,
    badges: Vec<(String, Option<String>, Color)>,
) {
    for (label, url, color) in badges {
        let col = spans.iter().map(Span::width).sum::<usize>() as u16;
        if let Some(url) = url {
            row_links.push(RowLink { col, len: label.chars().count() as u16, url });
        }
        spans.push(Span::styled(format!("{label}  "), Style::default().fg(color)));
    }
}

/// Preview chrome lines: `PR #12 OPEN · issue #7` (+ the PR title); `None` without links.
/// The links are on the first line.
pub(crate) fn link_header(links: &AgentLinks) -> Option<(Vec<Line<'static>>, Vec<RowLink>)> {
    // Not `links.is_empty()`: an account alone has no PR/issue to show here.
    if links.pr.is_none() && links.issue.is_none() {
        return None;
    }
    let mut spans = Vec::new();
    let mut row_links = Vec::new();
    let mut piece = |spans: &mut Vec<Span<'static>>, text: String, url: Option<&String>, color: Color| {
        if !spans.is_empty() {
            spans.push(Span::styled(" · ", Style::default().fg(theme::muted())));
        }
        let col = spans.iter().map(Span::width).sum::<usize>() as u16;
        if let Some(url) = url {
            // The clickable part is the label, not the state word after it.
            let len = text.split(' ').take(2).collect::<Vec<_>>().join(" ").chars().count() as u16;
            row_links.push(RowLink { col, len, url: url.clone() });
        }
        spans.push(Span::styled(text, Style::default().fg(color).add_modifier(Modifier::BOLD)));
    };
    if let Some(pr) = &links.pr {
        let state = pr.state.as_deref().map(|s| format!(" {s}")).unwrap_or_default();
        piece(&mut spans, format!("PR #{}{state}", pr.number), pr.url.as_ref(), pr_state_color(pr.state.as_deref()));
    }
    if let Some(issue) = &links.issue {
        piece(&mut spans, format!("issue #{}", issue.number), issue.url.as_ref(), theme::accent());
    }
    let mut lines = vec![Line::from(spans)];
    if let Some(title) = links.pr.as_ref().and_then(|p| p.title.as_deref()).filter(|t| !t.is_empty()) {
        lines.push(Line::from(Span::styled(title.to_string(), Style::default().fg(theme::muted()))));
    }
    Some((lines, row_links))
}

pub(crate) struct DrawState<'a> {
    pub(crate) rows: &'a [TreeRow],
    pub(crate) selected_row: usize,
    pub(crate) side_tab: SideTab,
    pub(crate) focus: FocusArea,
    pub(crate) preview_text: &'a str,
    pub(crate) preview_scroll: usize,
    /// PR / issue of the selected session, shown in the Preview chrome box.
    pub(crate) links: &'a AgentLinks,
    pub(crate) graph: Option<&'a GraphScene>,
    /// Full-screen Graph view open, with the selected node (position in the scene).
    pub(crate) graph_view: Option<usize>,
    pub(crate) composer_line: &'a str,
    pub(crate) composer_session: Option<&'a str>,
    /// Composer title: `answer` when the selection has a pending ask.
    pub(crate) composer_answer: bool,
    pub(crate) session_chrome: Option<&'a SessionChrome>,
    pub(crate) status_line: &'a str,
    /// Fleet counts drawn on the rule under the tab row; empty = plain rule.
    pub(crate) summary: &'a str,
    /// Stuck badges and costs of the rows.
    pub(crate) marks: &'a Marks,
}

/// One state → colour map for orch graph nodes; Fleet sessions map onto it.
pub(crate) fn node_state_color(state: NodeState) -> Color {
    match state {
        NodeState::Queued => theme::idle(),
        NodeState::Running => theme::ok(),
        NodeState::Done => theme::accent(),
        NodeState::Error => theme::bad(),
        NodeState::Blocked => theme::warn(),
        NodeState::Stale => theme::muted(),
    }
}

pub(crate) fn session_state_color(state: SessionState) -> Color {
    node_state_color(match state {
        SessionState::Idle | SessionState::Dormant => NodeState::Queued,
        SessionState::Working => NodeState::Running,
        SessionState::NeedsInput | SessionState::Blocked => NodeState::Blocked,
        SessionState::Done => NodeState::Done,
        SessionState::Error => NodeState::Error,
    })
}

/// Below this width the sidecar stacks under the tree instead of beside it.
pub(crate) const STACK_BELOW_COLS: u16 = 100;
/// Session chrome box: two info lines inside borders.
const CHROME_H: u16 = 4;
/// Sidecar rows needed to show it (tabs 1 + chrome 4 + body 4 + composer 2).
const SIDECAR_CHROME_MIN_H: u16 = 11;

fn tree_list_block(stacked: bool) -> Block<'static> {
    // RIGHT always: scrollbar paints the right border column; BOTTOM separates
    // the tree from the sidecar when stacked (width < STACK_BELOW_COLS).
    Block::default()
        .borders(if stacked {
            Borders::BOTTOM | Borders::RIGHT
        } else {
            Borders::RIGHT
        })
        .border_style(Style::default().fg(theme::muted()))
        .title(Span::styled(
            format!(" projects {} sessions ", Glyph::Arrow.ch()),
            Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD),
        ))
}

/// Inner list rect for mouse hit-testing (same as what [`draw_tree_column`] paints into).
pub(crate) fn tree_list_inner(area: ratatui::layout::Rect, stacked: bool) -> ratatui::layout::Rect {
    tree_list_block(stacked).inner(area)
}

/// `inner`: the tree list rows (inside its block), as stored by [`draw_fleet_body`].
pub(crate) fn row_index_from_mouse(
    inner: ratatui::layout::Rect,
    column: u16,
    row: u16,
    row_count: usize,
    selected_row: usize,
) -> Option<usize> {
    if column < inner.x || column >= inner.x + inner.width {
        return None;
    }
    if row < inner.y || row >= inner.y + inner.height {
        return None;
    }
    // The list is rendered with a fresh ListState each frame, so ratatui scrolls
    // just enough to show the selected row: offset = selected + 1 - height.
    let offset = (selected_row + 1).saturating_sub(inner.height as usize);
    let idx = (row - inner.y) as usize + offset;
    (idx < row_count).then_some(idx)
}

pub(crate) fn draw_app_screen(
    f: &mut Frame,
    app_tab: AppTab,
    state: DrawState<'_>,
    cfg: &Config,
    settings: &SettingsForm,
    config_path: &str,
    group_by: GroupBy,
    waiting_only: bool,
    show_help: bool,
    fleet_tree_rect: &mut Option<ratatui::layout::Rect>,
    sidecar_preview_rect: &mut Option<ratatui::layout::Rect>,
    side_tabs_rect: &mut Option<ratatui::layout::Rect>,
) {
    // Every frame, so a toggle in Settings shows at once.
    set_ascii_icons(cfg.ui.ascii_icons);
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(6),
            Constraint::Length(2),
        ])
        .split(f.area());

    let fleet_body = app_tab == AppTab::Fleet && state.graph_view.is_none();
    let legend = if fleet_body {
        fleet_legend(group_by, waiting_only)
    } else {
        Vec::new()
    };
    draw_tab_bar(f, root[0], app_tab, legend);

    match app_tab {
        AppTab::Fleet if state.graph_view.is_some() => {
            draw_graph_screen(f, root[1], state.graph, state.graph_view.unwrap_or(0));
        }
        AppTab::Fleet => {
            draw_fleet_body(f, root[1], &state, fleet_tree_rect, sidecar_preview_rect, side_tabs_rect)
        }
        AppTab::Settings => draw_settings(f, root[1], cfg, settings, config_path),
    }

    let help = if app_tab == AppTab::Fleet && state.focus == FocusArea::Composer {
        "composer: type · Enter send+↵ · Esc back".to_string()
    } else if app_tab == AppTab::Fleet && state.graph_view.is_some() {
        graph_footer(root[2].width).to_string()
    } else {
        help_for_tab(app_tab, settings.dirty)
    };
    // Row 1: keys, trimmed to fit; row 2: status (never pushes the keys off screen).
    let help_line = fit_footer(&help, root[2].width as usize);
    f.render_widget(
        Paragraph::new(vec![
            Line::raw(help_line),
            Line::raw(state.status_line),
        ]),
        root[2],
    );

    if show_help {
        draw_help_overlay(f, f.area());
    }
}

/// The events of one row or card, opened with `r`.
pub(crate) struct EventsView {
    pub(crate) title: String,
    pub(crate) lines: Vec<EventLine>,
}

/// Full-screen overlay: one event per line with its age, newest last. A short screen keeps
/// the newest.
pub(crate) fn draw_events_overlay(f: &mut Frame, area: ratatui::layout::Rect, view: &EventsView, now_ms: u64) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::accent()))
        .title(format!("events: {} (r / Esc close)", view.title));
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    let muted = Style::default().fg(theme::muted());
    if view.lines.is_empty() {
        f.render_widget(Paragraph::new("(no events)").style(muted), inner);
        return;
    }
    let skip = view.lines.len().saturating_sub(inner.height as usize);
    let lines: Vec<Line> = view.lines[skip..]
        .iter()
        .map(|e| {
            let age = age_label(now_ms.saturating_sub(e.ts) / 1000);
            Line::from(vec![
                Span::styled(format!("{age:>4}  "), muted),
                Span::styled(e.text.as_str(), Style::default().fg(theme::text())),
            ])
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

pub(crate) fn draw_help_overlay(f: &mut Frame, area: ratatui::layout::Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::accent()))
        .title("keyboard help (? / Esc close)");
    let inner = block.inner(area);
    // The Fleet screen is drawn underneath: wipe it so it cannot show between columns.
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    let text = fleet_help_text();
    if text.lines().count() <= inner.height as usize {
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), inner);
        return;
    }
    // Short terminal: two columns, Navigate + Sessions | View + Side tabs + App.
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(inner);
    for (groups, col) in [(HELP_LEFT, cols[0]), (HELP_RIGHT, cols[1])] {
        f.render_widget(Paragraph::new(fleet_help_groups(groups)).wrap(Wrap { trim: false }), col);
    }
}

/// State legend shown after the tab chips on the Fleet screen.
fn fleet_legend(group_by: GroupBy, waiting_only: bool) -> Vec<Span<'static>> {
    let mut parts = vec![
        Span::styled(format!("  {} idle ", Glyph::Idle.ch()), Style::default().fg(theme::idle())),
        Span::styled(format!("{} working ", Glyph::Working.ch()), Style::default().fg(theme::ok())),
        Span::styled(format!("{} needs ", Glyph::NeedsInput.ch()), Style::default().fg(theme::warn())),
        Span::styled(
            format!("{} blocked ", Glyph::Blocked.ch()),
            Style::default().fg(node_state_color(NodeState::Blocked)),
        ),
        Span::styled(
            format!("{} done", Glyph::Done.ch()),
            Style::default().fg(node_state_color(NodeState::Done)),
        ),
    ];
    if waiting_only {
        parts.push(Span::styled("  [waiting]", Style::default().fg(theme::warn())));
    }
    if group_by != GroupBy::Project {
        parts.push(Span::styled(
            format!("  group:{:?}", group_by),
            Style::default().fg(theme::proj()),
        ));
    }
    parts
}

pub(crate) fn draw_fleet_body(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    state: &DrawState<'_>,
    tree_rect: &mut Option<ratatui::layout::Rect>,
    preview_rect: &mut Option<ratatui::layout::Rect>,
    tabs_rect: &mut Option<ratatui::layout::Rect>,
) {
    // Rule under the tab row; the legend lives on the tab row itself.
    let inner = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(4)])
        .split(area);
    let mut rule = Block::default().borders(Borders::BOTTOM);
    if !state.summary.is_empty() {
        rule = rule.title_bottom(format!("─ {} ", state.summary));
    }
    f.render_widget(rule, inner[0]);

    let stacked = area.width < STACK_BELOW_COLS;
    let columns = if stacked {
        // Tree takes the rows it needs (title + rows + border), at most 45% of the body.
        let tree_h = (state.rows.len().max(1) as u16 + 2).min(inner[1].height * 45 / 100).max(3);
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(tree_h), Constraint::Min(0)])
            .split(inner[1])
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(38), Constraint::Percentage(62)])
            .split(inner[1])
    };

    *tree_rect = Some(tree_list_inner(columns[0], stacked));
    draw_tree_column(f, columns[0], state.rows, state.selected_row, None, stacked, state.marks);
    draw_sidecar(f, columns[1], state, preview_rect, tabs_rect);
}

pub(crate) fn draw_tree_column(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    rows: &[TreeRow],
    selected_row: usize,
    hovered_row: Option<usize>,
    stacked: bool,
    marks: &Marks,
) {
    let items: Vec<ListItem> = if rows.is_empty() {
        vec![ListItem::new(Span::styled(
            "(no projects or sessions)",
            Style::default().fg(theme::muted()),
        ))]
    } else {
        rows.iter()
            .enumerate()
            .map(|(i, row)| {
                let item = tree_row_parts(row, tree_list_block(stacked).inner(area).width, marks).0;
                // Hover is paint-only and must not look like selection.
                if hovered_row == Some(i) && i != selected_row {
                    item.style(Style::default().bg(theme::hover()))
                } else {
                    item
                }
            })
            .collect()
    };
    let len = items.len();
    let selected = format!("{} ", Glyph::Selected.ch());
    let list = List::new(items)
        .highlight_symbol(selected.as_str())
        .highlight_style(
            Style::default()
                .bg(theme::sel())
                .fg(theme::text())
                .add_modifier(Modifier::BOLD),
        )
        .block(tree_list_block(stacked));
    let mut list_state = ListState::default();
    list_state.select(Some(selected_row.min(rows.len().saturating_sub(1))));
    f.render_stateful_widget(list, area, &mut list_state);
    // Rows are one line each, shifted right by the 2-column highlight symbol.
    let inner = tree_list_block(stacked).inner(area);
    let offset = list_state.offset();
    for (i, row) in rows.iter().enumerate().skip(offset).take(inner.height as usize) {
        for l in tree_row_parts(row, inner.width, marks).1.into_iter().filter(|l| 2 + l.col + l.len <= inner.width) {
            record(f.buffer_mut(), inner.x + 2 + l.col, inner.y + (i - offset) as u16, l.len, &l.url);
        }
    }
    // RIGHT border column is reserved for the track (also when stacked + BOTTOM).
    draw_scrollbar(f, area, len, list_state.offset());
}

/// Depth 1 keeps the two-space indent; nested rows hang off their parent with `└ `.
fn tree_indent(depth: usize) -> String {
    if depth <= 1 {
        "  ".into()
    } else {
        format!("{}{} ", "  ".repeat(depth - 1), Glyph::Nested.ch())
    }
}

#[cfg(test)]
pub(crate) fn tree_row_item(row: &TreeRow) -> ListItem<'_> {
    tree_row_parts(row, u16::MAX, &Marks::default()).0
}

fn stuck_span(badge: String) -> Span<'static> {
    Span::styled(format!("{badge}  "), Style::default().fg(theme::warn()))
}

fn cost_span(marks: &Marks, agent: Option<&str>) -> Option<Span<'static>> {
    marks.cost(agent).map(|c| Span::styled(format!("{c}  "), Style::default().fg(theme::muted())))
}

/// The row's list item and the clickable links inside it, for a list `width` columns wide.
fn tree_row_parts<'a>(row: &'a TreeRow, width: u16, marks: &Marks) -> (ListItem<'a>, Vec<RowLink>) {
    let mut row_links = Vec::new();
    let item = match row {
        TreeRow::Project {
            name,
            path,
            session_count,
            worker_count,
            expanded,
            ..
        } => {
            let chevron = if *expanded { Glyph::Expanded } else { Glyph::Collapsed }.ch();
            let counts = if *worker_count > 0 {
                format!("({session_count} sess · {worker_count} orch) ")
            } else {
                format!("({session_count}) ")
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{} ", chevron), Style::default().fg(theme::muted())),
                Span::styled(format!("{} ", Glyph::Project.ch()), Style::default().fg(theme::accent())),
                Span::styled(
                    format!("{} ", name),
                    Style::default()
                        .fg(theme::proj())
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(counts, Style::default().fg(theme::muted())),
                Span::styled(path.clone(), Style::default().fg(theme::muted())),
            ]))
        }
        TreeRow::Child { row, depth, .. } => {
            // Workers keep their gear while running so they read apart from sessions;
            // a blocked worker uses the Graph / Steps blocked glyph and colour.
            let (icon, color) = match (row.kind, row.state) {
                (ChildKind::Worker, SessionState::Working) => (Glyph::Worker.ch(), theme::ok()),
                (ChildKind::Worker, SessionState::Idle) => (Glyph::WorkerIdle.ch(), theme::idle()),
                (ChildKind::Worker, SessionState::Blocked | SessionState::Error) => {
                    (NodeState::Blocked.icon(), node_state_color(NodeState::Blocked))
                }
                (ChildKind::Run, SessionState::Working) => (Glyph::Run.ch(), theme::ok()),
                (_, st) => (state_icon(st), session_state_color(st)),
            };
            // (bold, muted): workers lead with their issue id, sub-agents with their name.
            let (head, tail) = match row.kind {
                ChildKind::Worker => (format!("#{} ", row.id), row.label.clone()),
                ChildKind::Subagent => (
                    format!("{}  ", row.label),
                    row.id.chars().take(8).collect::<String>(),
                ),
                ChildKind::Run => (format!("run {} ", row.id), row.label.clone()),
            };
            let mut spans = vec![
                Span::raw(tree_indent(*depth)),
                Span::styled(format!("{icon} "), Style::default().fg(color)),
            ];
            push_name_and_ask(&mut spans, head, "", row.pending_ask, row.ask.as_ref(), width);
            let agent = row.agent_id.as_deref();
            spans.extend(marks.stuck(agent).map(stuck_span));
            let pr = AgentLinks { pr: row.links.pr.clone(), ..Default::default() };
            push_badges(&mut spans, &mut row_links, link_badges(&pr, None));
            spans.extend(cost_span(marks, agent));
            spans.extend(inbox_badge_span(row.unread));
            spans.push(Span::styled(tail, Style::default().fg(theme::muted())));
            ListItem::new(Line::from(spans))
        }
        TreeRow::Session {
            session: s,
            depth,
            expanded,
        } => {
            let icon = session_row_icon(s);
            let mut spans = vec![Span::raw(tree_indent(*depth))];
            if let Some(open) = expanded {
                let chevron = if *open { Glyph::Expanded } else { Glyph::Collapsed }.ch();
                spans.push(Span::styled(format!("{chevron} "), Style::default().fg(theme::muted())));
            }
            spans.push(Span::styled(
                format!("{} ", icon),
                Style::default().fg(session_state_color(s.state)),
            ));
            push_name_and_ask(&mut spans, s.name.clone(), "  ", s.pending_ask, s.ask.as_ref(), width);
            spans.extend(inbox_badge_span(s.unread));
            let agent = s.cdamux_id.as_deref();
            // The detector's badge replaces the age-only `⚠` mark.
            if let Some(badge) = marks.stuck(agent) {
                spans.push(stuck_span(badge));
            } else if s.working_stale {
                spans.push(Span::styled(
                    format!("{}  ", Glyph::Warning.ch()),
                    Style::default().fg(theme::warn()),
                ));
            }
            push_badges(&mut spans, &mut row_links, link_badges(&s.links, s.issue));
            spans.extend(cost_span(marks, agent));
            let account = s.links.account.as_deref().map(|a| format!("@{a}")).unwrap_or_default();
            spans.push(Span::styled(
                format!("{}{account}  ", s.agent),
                Style::default().fg(theme::muted()),
            ));
            spans.push(Span::styled(s.path.clone(), Style::default().fg(theme::muted())));
            ListItem::new(Line::from(spans))
        }
        // Dimmed with a hollow marker: a restore record, not a running session.
        TreeRow::Dormant { record, depth } => {
            let dim = Style::default().fg(theme::idle());
            ListItem::new(Line::from(vec![
                Span::raw(tree_indent(*depth)),
                Span::styled(format!("{} ", Glyph::Dormant.ch()), dim),
                Span::styled(format!("{}  ", record.name), dim.add_modifier(Modifier::ITALIC)),
                Span::styled(format!("dormant · {}  ", record.agent), dim),
                Span::styled(record.cwd.to_string_lossy().into_owned(), dim),
            ]))
        }
        TreeRow::GlobalHeader => ListItem::new(Line::from(Span::styled(
            "— global orchestrator",
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::ITALIC),
        ))),
        TreeRow::UnassignedHeader => ListItem::new(Line::from(Span::styled(
            "— unassigned sessions",
            Style::default()
                .fg(theme::warn())
                .add_modifier(Modifier::ITALIC),
        ))),
    };
    (item, row_links)
}

pub(crate) fn draw_sidecar(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    state: &DrawState,
    preview_rect: &mut Option<ratatui::layout::Rect>,
    tabs_rect: &mut Option<ratatui::layout::Rect>,
) {
    // Only a session row can receive text: projects / workers get the rows back.
    let show_composer = state.side_tab == SideTab::Preview && state.composer_session.is_some();
    // The chrome box needs tabs + chrome + a 4-row body + composer; drop it on short panes.
    let show_chrome = state.side_tab == SideTab::Preview
        && state.session_chrome.is_some()
        && area.height >= SIDECAR_CHROME_MIN_H;
    // PR / issue rows inside the chrome box. On a short pane the body shrinks to 2 rows
    // before they are dropped.
    let (mut link_lines, links) =
        link_header(state.links).filter(|_| show_chrome).unwrap_or_default();
    link_lines.truncate(area.height.saturating_sub(SIDECAR_CHROME_MIN_H - 2) as usize);
    let chrome_h = if show_chrome { CHROME_H + link_lines.len() as u16 } else { 0 };
    let mut constraints = vec![
        Constraint::Length(1),
        Constraint::Length(chrome_h),
        Constraint::Min(1),
    ];
    if show_composer {
        // Top border (with the label) + one input row.
        constraints.push(Constraint::Length(2));
    }
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let mut tabs = Vec::new();
    for t in SIDE_TABS {
        if !tabs.is_empty() {
            tabs.push(Span::styled(SIDE_TAB_SEP, Style::default().fg(theme::muted())));
        }
        let style = if t == state.side_tab {
            Style::default()
                .fg(theme::accent())
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(theme::muted())
        };
        tabs.push(Span::styled(format!(" {} ", t.label()), style));
    }
    f.render_widget(Paragraph::new(Line::from(tabs)), vertical[0]);
    *tabs_rect = Some(vertical[0]);

    // Layout is always [tabs, chrome?, body, composer?]. Chrome may be height 0
    // when hidden — body is still index 2 (was wrongly 1 → zero-height / black panel).
    let preview_idx = 2;
    if show_chrome {
        let chrome = state.session_chrome.unwrap();
        let chrome_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::muted()))
            .title(Span::styled(
                " session ",
                Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD),
            ))
            .style(Style::default().bg(theme::sel()));
        let inner = chrome_block.inner(vertical[1]);
        f.render_widget(chrome_block, vertical[1]);
        // A linked issue is shown (clickable) below: do not repeat the branch one.
        let text = match state.links.issue {
            Some(_) if !link_lines.is_empty() => {
                SessionChrome { issue: None, ..chrome.clone() }.lines()
            }
            _ => chrome.lines(),
        };
        let info_h = text.len() as u16;
        f.render_widget(
            Paragraph::new(text.join("\n")).style(
                Style::default()
                    .fg(theme::text())
                    .bg(theme::sel())
                    .add_modifier(Modifier::DIM),
            ),
            inner,
        );
        if info_h < inner.height && !link_lines.is_empty() {
            let rest = ratatui::layout::Rect {
                y: inner.y + info_h,
                height: inner.height - info_h,
                ..inner
            };
            f.render_widget(Paragraph::new(link_lines).style(Style::default().bg(theme::sel())), rest);
            for l in links.iter().filter(|l| l.col + l.len <= rest.width) {
                record(f.buffer_mut(), rest.x + l.col, rest.y, l.len, &l.url);
            }
        }
    }

    *preview_rect = Some(vertical[preview_idx]);
    if state.side_tab == SideTab::Graph {
        draw_graph_panel(f, vertical[preview_idx], state.graph, None);
        return;
    }
    let body = vertical[preview_idx];
    f.render_widget(preview_paragraph(state.preview_text, state.preview_scroll, body), body);

    if show_composer {
        let composer_idx = preview_idx + 1;
        let area = vertical[composer_idx];
        let target = state
            .composer_session
            .map(|n| format!("{} {n}", Glyph::Arrow.ch()))
            .unwrap_or_else(|| format!("{} (no session)", Glyph::Arrow.ch()));
        let border_color = if state.focus == FocusArea::Composer {
            theme::accent()
        } else {
            theme::muted()
        };
        let editing = state.focus == FocusArea::Composer;
        let avail = (area.width as usize).saturating_sub(target.chars().count() + 3);
        let line = Line::from(vec![
            Span::raw(format!("{target} ")),
            text_field(state.composer_line, editing, avail),
        ]);
        let title = if state.composer_answer {
            COMPOSER_ANSWER_LABEL
        } else {
            COMPOSER_LABEL
        };
        let composer = Paragraph::new(line).block(
            Block::default()
                .borders(Borders::TOP)
                .border_style(Style::default().fg(border_color))
                .title(title),
        );
        f.render_widget(composer, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cdamux_core::EnrichedSession;

    #[test]
    fn link_header_ignores_an_account_without_pr_or_issue() {
        let account_only = AgentLinks { account: Some("perso".into()), ..Default::default() };
        assert!(link_header(&account_only).is_none());
        let with_pr = AgentLinks {
            pr: Some(cdamux_core::LinkRef {
                number: 12,
                url: None,
                state: None,
                title: None,
                checks: None,
                checked_at: None,
            }),
            ..account_only
        };
        assert!(link_header(&with_pr).is_some());
    }

    #[test]
    fn orch_glyph_and_inbox_badge_text() {
        let orch = EnrichedSession {
            role: Some("orchestrator".into()),
            state: SessionState::Working,
            ..Default::default()
        };
        assert_eq!(session_row_icon(&orch), Glyph::Orch.ch());
        assert_eq!(
            session_row_icon(&EnrichedSession {
                state: SessionState::Idle,
                ..Default::default()
            }),
            '○'
        );
        assert_eq!(inbox_badge_span(2).map(|s| s.content.into_owned()).as_deref(), Some("✉2 "));
        assert_eq!(inbox_badge_span(0), None);
        assert_eq!([45, 240, 7200, 200_000].map(age_label), ["45s", "4m", "2h", "2d"]);
    }

    fn session_rows(n: usize) -> Vec<TreeRow> {
        (0..n)
            .map(|i| TreeRow::Session {
                session: EnrichedSession {
                    name: format!("s{i:02}"),
                    ..Default::default()
                },
                depth: 1,
                expanded: None,
            })
            .collect()
    }

    /// Rightmost column of the tree area (RIGHT border / scrollbar track).
    fn tree_right_column(term: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
        let buf = term.backend().buffer();
        let x = buf.area.width - 1;
        (0..buf.area.height).map(|y| buf[(x, y)].symbol()).collect()
    }

    #[test]
    fn tree_scrollbar_only_when_overflowing() {
        for stacked in [false, true] {
            let mut term =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).unwrap();
            term.draw(|f| draw_tree_column(f, f.area(), &session_rows(5), 0, None, stacked, &Marks::default()))
                .unwrap();
            let col = tree_right_column(&term);
            assert!(
                col.chars().all(|c| c == '│' || c == '┘' || c == '─'),
                "stacked={stacked}: no scrollbar expected: {col}"
            );
            // Last content column must stay clear of the thumb (RIGHT border reserved).
            let buf = term.backend().buffer();
            let x = buf.area.width - 2;
            let content_col: String = (0..buf.area.height).map(|y| buf[(x, y)].symbol()).collect();
            assert!(
                !content_col.contains('█'),
                "stacked={stacked}: thumb must not overwrite text: {content_col}"
            );

            term.draw(|f| draw_tree_column(f, f.area(), &session_rows(30), 29, None, stacked, &Marks::default()))
                .unwrap();
            let col = tree_right_column(&term);
            assert!(
                col.contains('█'),
                "stacked={stacked}: scrollbar thumb expected: {col}"
            );
            let buf = term.backend().buffer();
            let x = buf.area.width - 2;
            let content_col: String = (0..buf.area.height).map(|y| buf[(x, y)].symbol()).collect();
            assert!(
                !content_col.contains('█'),
                "stacked={stacked}: thumb must stay on border column: {content_col}"
            );
        }
    }

    #[test]
    fn mouse_click_accounts_for_scroll_offset() {
        let area = ratatui::layout::Rect::new(0, 0, 40, 20);
        let inner = tree_list_block(false).inner(area);
        let h = inner.height as usize;
        // Not scrolled: first visible row is row 0.
        assert_eq!(row_index_from_mouse(inner, inner.x, inner.y, 30, 0), Some(0));
        // Row `h + 4` selected: offset is 5, so the top visible row is row 5.
        assert_eq!(row_index_from_mouse(inner, inner.x, inner.y, 30, h + 4), Some(5));
        // Click past the last row, or on the border column.
        assert_eq!(row_index_from_mouse(inner, inner.x, inner.y + 2, 2, 0), None);
        assert_eq!(row_index_from_mouse(inner, area.width - 1, inner.y, 30, 0), None);
    }

    #[test]
    fn preview_scroll_is_clamped_both_ways() {
        // 10 lines, 4 visible: from the tail (0) up to the first line (6).
        assert_eq!(scroll_preview(0, 3, 10, 4), 3);
        assert_eq!(scroll_preview(5, 3, 10, 4), 6);
        assert_eq!(scroll_preview(2, -3, 10, 4), 0);
        // Capture shorter than the view: never scrolls.
        assert_eq!(scroll_preview(0, 3, 2, 4), 0);
    }

    #[test]
    fn side_tab_cycles() {
        assert_eq!(SideTab::Preview.next(), SideTab::Graph);
        assert_eq!(SideTab::Graph.next(), SideTab::Preview);
    }

    #[test]
    fn side_tab_click_hits_each_label_and_not_the_rest() {
        // ` Preview · Graph ` starting at column 40.
        let strip = ratatui::layout::Rect::new(40, 2, 60, 1);
        assert_eq!(side_tab_at(strip, 40, 2), Some(SideTab::Preview));
        assert_eq!(side_tab_at(strip, 48, 2), Some(SideTab::Preview));
        assert_eq!(side_tab_at(strip, 49, 2), None, "separator");
        assert_eq!(side_tab_at(strip, 50, 2), Some(SideTab::Graph));
        assert_eq!(side_tab_at(strip, 56, 2), Some(SideTab::Graph));
        assert_eq!(side_tab_at(strip, 57, 2), None);
        assert_eq!(side_tab_at(strip, 39, 2), None);
        assert_eq!(side_tab_at(strip, 40, 3), None);
    }

    #[test]
    fn preview_renders_ansi_color() {
        let raw = "\x1b[32mgreen\x1b[0m";
        let lines = preview_display_lines(raw, 0, 10);
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].spans.is_empty());
    }

    #[test]
    fn click_reads_the_wrapped_preview_row() {
        let area = ratatui::layout::Rect::new(10, 5, 12, 3);
        let raw = "old\nold\nsee the file foam/a.md";
        // The long line wraps onto the last two of the three rows.
        let (line, at) = preview_row_at(raw, 0, area, 12, 7).unwrap();
        assert_eq!(cdamux_core::foam_doc_at(&line, at).unwrap().0, "foam/a.md", "{line:?}");
        assert_eq!(preview_row_at(raw, 0, area, 9, 7), None);
    }

    #[test]
    fn preview_window_anchors_to_tail() {
        let raw = (0..10)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = preview_display_lines(&raw, 0, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].to_string().contains("line9"));
        assert!(lines[0].to_string().contains("line7"));
    }
}

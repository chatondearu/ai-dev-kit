//! Fleet keymap registry: one table drives key mapping, footer, and `?` help.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardAction {
    None,
    Quit,
    Attach,
    Spawn,
    SelectNext,
    SelectPrev,
    Collapse,
    Expand,
    FocusComposer,
    CycleSideTab,
    StartReview,
    ToggleWaitingFilter,
    FoldAll,
    CycleGroupBy,
    /// Full-screen focus graph of the selected row.
    GraphView,
    /// Keep the focus of the graph whatever is selected.
    PinFocus,
    /// Graph of all projects, or around the selection.
    GraphMode,
    ToggleHelp,
    KillSession,
    /// Dismiss finished/orphan under-session run or worker (#336).
    Dismiss,
    ForkSession,
    RenameSession,
    /// Open the composer on the row's pending ask.
    AnswerAsk,
    /// Open the row's PR, else its issue (`feat/<n>-*` / worktree), via `gh … --web`.
    OpenLink,
    /// Open the selected repo's `foam/` in the `[open]` app.
    OpenFoam,
    /// Same for `foam/board/`.
    OpenBoard,
    /// Last events of the row's agent.
    Events,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Navigate,
    Session,
    View,
    /// Keys that only act while a given side tab is open.
    SideTabs,
    App,
}

impl Group {
    const ALL: [Group; 5] =
        [Group::Navigate, Group::Session, Group::View, Group::SideTabs, Group::App];

    fn title(self) -> &'static str {
        match self {
            Group::Navigate => "Navigate",
            Group::Session => "Sessions",
            Group::View => "View",
            Group::SideTabs => "Side tabs",
            Group::App => "App",
        }
    }
}

pub struct Binding {
    /// Keys matched by `map_key_event`; empty = handled elsewhere (help-only row).
    pub codes: &'static [KeyCode],
    pub ctrl: bool,
    pub label: &'static str,
    pub action: DashboardAction,
    pub help: &'static str,
    /// Short footer label; `None` keeps the binding in `?` only.
    pub footer: Option<&'static str>,
    pub group: Group,
}

const fn b(
    codes: &'static [KeyCode],
    label: &'static str,
    action: DashboardAction,
    help: &'static str,
    footer: Option<&'static str>,
    group: Group,
) -> Binding {
    Binding { codes, ctrl: false, label, action, help, footer, group }
}

use DashboardAction as A;
use Group as G;
use KeyCode as K;

pub const FLEET_KEYMAP: &[Binding] = &[
    b(&[K::Down, K::Char('j')], "j ↓", A::SelectNext, "next row", Some("j/k nav"), G::Navigate),
    b(&[K::Up, K::Char('k')], "k ↑", A::SelectPrev, "previous row", None, G::Navigate),
    b(&[K::Left, K::Char('h')], "h ←", A::Collapse, "collapse row", None, G::Navigate),
    b(&[K::Right, K::Char('l')], "l →", A::Expand, "expand row", None, G::Navigate),
    b(&[K::Char('F')], "F", A::FoldAll, "fold/unfold all groups", None, G::Navigate),
    b(&[], "click", A::None, "select row", None, G::Navigate),
    b(&[K::Enter], "Enter", A::Attach, "attach / restore", Some("Enter attach"), G::Session),
    b(&[K::Char('n')], "n", A::Spawn, "new session (Fleet)", Some("n new"), G::Session),
    b(&[K::Char('m')], "m", A::RenameSession, "rename session", Some("m rename"), G::Session),
    b(&[K::Char('f')], "f", A::ForkSession, "fork session", Some("f fork"), G::Session),
    b(&[K::Char('x')], "x", A::KillSession, "kill / forget (x x)", Some("x kill"), G::Session),
    b(&[K::Char('d')], "d", A::Dismiss, "dismiss finished/orphan", Some("d dismiss"), G::Session),
    b(&[K::Char('o')], "o", A::OpenLink, "open PR / issue", Some("o open"), G::Session),
    b(&[K::Char('e')], "e", A::OpenFoam, "open foam/ in app", Some("e foam"), G::Session),
    b(&[K::Char('E')], "E", A::OpenBoard, "open foam/board/", None, G::Session),
    b(&[K::Char(' ')], "Space", A::FocusComposer, "send text", Some("Space send"), G::Session),
    b(&[K::Char('a')], "a", A::AnswerAsk, "answer ask", None, G::Session),
    Binding { codes: &[K::Char('r')], ctrl: true, label: "Ctrl+R", action: A::StartReview, help: "hunk review TUI", footer: None, group: G::Session },
    // Help text ≤ 22 chars: the two-column `?` overlay wraps longer rows at 80 cols.
    // The Graph view lists its own keys in its footer.
    b(&[K::Tab], "Tab", A::CycleSideTab, "next side tab", None, G::View),
    b(&[K::Char('r')], "r", A::Events, "last events", None, G::View),
    b(&[K::Char('g')], "g", A::GraphView, "graph full screen", Some("g graph"), G::View),
    b(&[K::Char('p')], "p", A::PinFocus, "pin graph focus", None, G::View),
    b(&[K::Char('v')], "v", A::GraphMode, "graph focus / all", None, G::View),
    // Full-screen Graph view only: routed there, never by this map.
    b(&[], "f  + -", A::None, "graph filter, size", None, G::View),
    b(&[K::Char('w')], "w", A::ToggleWaitingFilter, "waiting filter (◆)", None, G::View),
    b(&[K::Char('G')], "G", A::CycleGroupBy, "group_by (not saved)", None, G::View),
    b(&[], "PgUp PgDn [ ]", A::None, "Preview: scroll", None, G::SideTabs),
    b(&[], "click", A::None, "switch side tab", None, G::SideTabs),
    b(&[], "click foam .md", A::None, "open in app", None, G::SideTabs),
    b(&[], "1 / 2", A::None, "Fleet / Settings tab", Some("1/2 tabs"), G::App),
    b(&[K::Char('?')], "?", A::ToggleHelp, "this help", Some("? help"), G::App),
    b(&[K::Char('q')], "q", A::Quit, "quit", Some("q quit"), G::App),
    Binding { codes: &[K::Char('c')], ctrl: true, label: "Ctrl+C", action: A::Quit, help: "quit", footer: None, group: G::App },
];

pub fn map_key_event(key: KeyEvent) -> DashboardAction {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let hit = FLEET_KEYMAP
        .iter()
        .find(|bind| bind.ctrl == ctrl && bind.codes.contains(&key.code));
    hit.map_or(A::None, |bind| bind.action)
}

pub fn fleet_footer() -> String {
    FLEET_KEYMAP
        .iter()
        .filter_map(|bind| bind.footer)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Help rows for `groups`; the `?` overlay splits the groups into two columns when short.
pub fn fleet_help_groups(groups: &[Group]) -> String {
    let mut out = String::new();
    for group in groups {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(group.title());
        out.push('\n');
        for bind in FLEET_KEYMAP.iter().filter(|bind| bind.group == *group) {
            out.push_str(&format!("  {:<14} {}\n", bind.label, bind.help));
        }
    }
    // The key table is const: its one state glyph is swapped here.
    let needs = cdamux_core::Glyph::NeedsInput;
    out.replace(needs.forms().0, &needs.ch().to_string())
}

pub const HELP_LEFT: &[Group] = &[Group::Navigate, Group::Session];
pub const HELP_RIGHT: &[Group] = &[Group::View, Group::SideTabs, Group::App];

pub fn fleet_help_text() -> String {
    fleet_help_groups(&Group::ALL)
}

/// Keep the footer on one row: drop items (right to left) before the last two
/// (`? help · q quit`), so the way out stays visible on narrow terminals.
pub fn fit_footer(footer: &str, width: usize) -> String {
    let sep = if footer.contains(" · ") { " · " } else { "·" };
    let mut items: Vec<&str> = footer.split(sep).collect();
    let len = |items: &[&str]| items.join(sep).chars().count();
    while len(&items) > width && items.len() > 2 {
        items.remove(items.len() - 3);
    }
    items.join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn session_keys_map() {
        assert_eq!(map_key_event(key(K::Char('m'))), A::RenameSession);
        assert_eq!(map_key_event(key(K::Char('f'))), A::ForkSession);
        assert_eq!(map_key_event(key(K::Char('x'))), A::KillSession);
        assert_eq!(map_key_event(key(K::Char('d'))), A::Dismiss);
        assert_eq!(map_key_event(key(K::Char('e'))), A::OpenFoam);
        assert_eq!(map_key_event(key(K::Char('E'))), A::OpenBoard);
        assert_eq!(map_key_event(key(K::Char('k'))), A::SelectPrev);
        assert_eq!(map_key_event(key(K::Down)), A::SelectNext);
        assert_eq!(map_key_event(key(K::Esc)), A::None);
        assert_eq!(map_key_event(key(K::Char('g'))), A::GraphView);
        assert_eq!(map_key_event(key(K::Char('G'))), A::CycleGroupBy);
        assert_eq!(map_key_event(KeyEvent::new(K::Char('c'), KeyModifiers::CONTROL)), A::Quit);
        assert_eq!(map_key_event(KeyEvent::new(K::Char('m'), KeyModifiers::CONTROL)), A::None);
    }

    #[test]
    fn footer_lists_session_keys() {
        let footer = fleet_footer();
        for part in ["g graph", "m rename", "f fork", "x kill", "d dismiss", "o open", "Enter attach", "? help"] {
            assert!(footer.contains(part), "{footer}");
        }
    }

    #[test]
    fn h_collapses_l_expands() {
        assert_eq!(map_key_event(key(K::Char('h'))), A::Collapse);
        assert_eq!(map_key_event(key(K::Left)), A::Collapse);
        assert_eq!(map_key_event(key(K::Char('l'))), A::Expand);
        assert_eq!(map_key_event(key(K::Right)), A::Expand);
    }

    #[test]
    fn footer_fits_width_and_keeps_quit() {
        let footer = fleet_footer();
        assert_eq!(fit_footer(&footer, 500), footer);
        let short = fit_footer(&footer, 40);
        assert!(short.chars().count() <= 40, "{short}");
        assert!(short.starts_with("j/k nav") && short.ends_with("? help · q quit"), "{short}");
        assert_eq!(fit_footer("a · b · c", 1), "b · c");
    }

    #[test]
    fn help_is_grouped_and_complete() {
        let help = fleet_help_text();
        for title in ["Navigate\n", "Sessions\n", "View\n", "Side tabs\n", "App\n"] {
            assert!(help.contains(title), "{help}");
        }
        for line in [
            "rename session",
            "fork session",
            "kill / forget (x x)",
            "dismiss finished/orphan",
            "attach / restore",
            "new session (Fleet)",
            "graph full screen",
            "pin graph focus",
            "graph focus / all",
            "graph filter, size",
            "group_by (not saved)",
            "last events",
            "hunk review TUI",
            "switch side tab",
            "open foam/ in app",
            "open foam/board/",
            "click foam .md",
        ] {
            assert!(help.contains(line), "{help}");
        }
        for gone in ["Foam", "Board", "Review:"] {
            assert!(!help.contains(gone), "{gone}: {help}");
        }
        // Removed by ADR-022 slice 3: Board highlight, tabs beyond 2.
        assert!(!help.contains("highlight") && !help.contains("1-5"), "{help}");
        for g in Group::ALL {
            assert!(HELP_LEFT.contains(&g) ^ HELP_RIGHT.contains(&g), "{g:?} in exactly one column");
        }
    }

    #[test]
    fn help_only_rows_never_match_keys() {
        // `s`, `S`, Settings `d` are routed by their tab, never by the Fleet map.
        assert_eq!(map_key_event(key(K::Char('s'))), A::None);
        assert_eq!(map_key_event(key(K::Char('S'))), A::None);
        assert_eq!(map_key_event(key(K::Char('n'))), A::Spawn);
    }
}

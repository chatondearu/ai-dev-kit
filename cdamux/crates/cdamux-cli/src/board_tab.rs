//! Fleet Board tab: read-only live projection (ADR-021). Never writes foam.

use cdamux_core::{BoardSnapshot, BOARD_COLUMNS};
use crossterm::event::KeyCode;

pub(crate) const BOARD_FOOTER: &str = "board: s scope (read-only) · ? help · q quit";

#[derive(Debug, Clone, Default)]
pub(crate) struct BoardScopeIds {
    pub project: Option<String>,
    pub session: Option<String>,
    pub orch: Option<String>,
}

pub(crate) fn initial_board_scope(ids: &BoardScopeIds) -> String {
    ids.project
        .as_ref()
        .map(|p| format!("project:{p}"))
        .unwrap_or_else(|| "global".into())
}

/// `global` → `project` → `session` → `orch`, skipping a step with no id.
pub(crate) fn cycle_board_scope(current: &str, ids: &BoardScopeIds) -> String {
    let order: Vec<String> = {
        let mut o = vec!["global".to_string()];
        if let Some(p) = &ids.project {
            o.push(format!("project:{p}"));
        }
        if let Some(s) = &ids.session {
            o.push(format!("session:{s}"));
        }
        if let Some(id) = &ids.orch {
            o.push(format!("orch:{id}"));
        }
        o
    };
    if order.len() == 1 {
        return "global".into();
    }
    let idx = order.iter().position(|s| s == current).unwrap_or(0);
    order[(idx + 1) % order.len()].clone()
}

/// Board-only keys while the tab is open and no modal is up. `None` = leave to Fleet
/// (`j/k` keep moving the tree: the board has no card action).
pub(crate) fn board_key(code: KeyCode) -> Option<BoardKey> {
    match code {
        KeyCode::Char('s') => Some(BoardKey::CycleScope),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardKey {
    CycleScope,
}

pub(crate) fn format_board(snap: &BoardSnapshot) -> String {
    let mut out = format!(
        "scope {}  ready:{}  in-progress:{}  in-review:{}  blocked:{}  done:{}\n",
        snap.scope,
        snap.counts.ready,
        snap.counts.in_progress,
        snap.counts.in_review,
        snap.counts.blocked,
        snap.counts.done
    );
    for col in BOARD_COLUMNS {
        let cards: Vec<&cdamux_core::BoardCardView> =
            snap.cards.iter().filter(|c| c.column == col).collect();
        out.push('\n');
        out.push_str(&col.to_uppercase());
        out.push('\n');
        if cards.is_empty() {
            out.push_str("  (empty)\n");
            continue;
        }
        for c in cards {
            let live = c
                .live
                .as_ref()
                .map(|l| format!("  {} {}", l.status, l.worker))
                .unwrap_or_default();
            let issue = c
                .github_issue
                .map(|n| format!(" #{n}"))
                .unwrap_or_default();
            out.push_str(&format!("  {}{}  {}{live}\n", c.id, issue, c.priority));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_skips_missing_ids() {
        let ids = BoardScopeIds {
            project: Some("kit".into()),
            session: None,
            orch: Some("a-o".into()),
        };
        assert_eq!(initial_board_scope(&ids), "project:kit");
        assert_eq!(cycle_board_scope("project:kit", &ids), "orch:a-o");
        assert_eq!(cycle_board_scope("orch:a-o", &ids), "global");
        assert_eq!(cycle_board_scope("global", &ids), "project:kit");
    }

    #[test]
    fn board_keys_do_not_include_write() {
        assert_eq!(board_key(KeyCode::Char('s')), Some(BoardKey::CycleScope));
        assert_eq!(board_key(KeyCode::Char('w')), None);
        assert_eq!(board_key(KeyCode::Enter), None);
    }

    #[test]
    fn board_leaves_tree_keys_to_fleet() {
        for code in [KeyCode::Char('j'), KeyCode::Char('k'), KeyCode::Down, KeyCode::Up] {
            assert_eq!(board_key(code), None, "{code:?}");
        }
    }
}

//! Fleet Board tab: read-only live projection (ADR-021). Never writes foam.

use cdamux_core::{BoardSnapshot, BOARD_COLUMNS};
use crossterm::event::KeyCode;

pub(crate) const BOARD_FOOTER: &str =
    "board: j/k highlight · s scope · ? keys (read-only, no foam write)";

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

pub(crate) fn move_board_highlight(cur: usize, delta: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let next = cur as i32 + delta;
    next.clamp(0, (len - 1) as i32) as usize
}

/// Board-only keys while the tab is open and no modal is up. `None` = leave to Fleet.
pub(crate) fn board_key(code: KeyCode) -> Option<BoardKey> {
    match code {
        KeyCode::Char('j') | KeyCode::Down => Some(BoardKey::Next),
        KeyCode::Char('k') | KeyCode::Up => Some(BoardKey::Prev),
        KeyCode::Char('s') => Some(BoardKey::CycleScope),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardKey {
    Next,
    Prev,
    CycleScope,
}

pub(crate) fn format_board(snap: &BoardSnapshot, highlight: usize) -> String {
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
        let cards: Vec<(usize, &cdamux_core::BoardCardView)> = snap
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| c.column == col)
            .collect();
        out.push('\n');
        out.push_str(&col.to_uppercase());
        out.push('\n');
        if cards.is_empty() {
            out.push_str("  (empty)\n");
            continue;
        }
        for (i, c) in cards {
            let mark = if i == highlight { ">" } else { " " };
            let live = c
                .live
                .as_ref()
                .map(|l| format!("  {} {}", l.status, l.worker))
                .unwrap_or_default();
            let issue = c
                .github_issue
                .map(|n| format!(" #{n}"))
                .unwrap_or_default();
            out.push_str(&format!("{mark} {}{}  {}{live}\n", c.id, issue, c.priority));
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
        assert_eq!(board_key(KeyCode::Char('j')), Some(BoardKey::Next));
        assert_eq!(board_key(KeyCode::Char('s')), Some(BoardKey::CycleScope));
        assert_eq!(board_key(KeyCode::Char('w')), None);
        assert_eq!(board_key(KeyCode::Enter), None);
        assert_eq!(move_board_highlight(0, -1, 3), 0);
        assert_eq!(move_board_highlight(0, 1, 3), 1);
        assert_eq!(move_board_highlight(2, 1, 3), 2);
    }
}

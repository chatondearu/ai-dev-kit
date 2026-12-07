//! Application-level tabs (Fleet, Settings — ADR-022).

use crate::keymap::fleet_footer;
use crate::settings_form::SETTINGS_FOOTER;
use cdamux_core::GroupBy;
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

pub const CLR_TEXT: Color = Color::Rgb(230, 234, 240);
pub const CLR_MUTED: Color = Color::Rgb(139, 149, 168);
pub const CLR_ACCENT: Color = Color::Rgb(110, 181, 255);
pub const CLR_PROJECT: Color = Color::Rgb(158, 200, 255);
pub const CLR_OK: Color = Color::Rgb(107, 207, 142);
pub const CLR_WARN: Color = Color::Rgb(232, 184, 74);
pub const CLR_SEL_BG: Color = Color::Rgb(42, 49, 64);
/// Darker than the panel — text-field / composer input fill.
pub const CLR_INPUT_BG: Color = Color::Rgb(12, 14, 20);
const CLR_PANEL: Color = Color::Rgb(20, 24, 32);

pub fn screen_block(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(CLR_MUTED))
        .style(Style::default().bg(CLR_PANEL))
        .title(
            Line::from(Span::styled(
                format!(" {title} "),
                Style::default()
                    .fg(CLR_ACCENT)
                    .add_modifier(Modifier::BOLD),
            )),
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTab {
    Fleet,
    Settings,
}

impl AppTab {
    pub const ALL: [AppTab; 2] = [AppTab::Fleet, AppTab::Settings];

    pub fn from_digit(c: char) -> Option<Self> {
        match c {
            '1' => Some(AppTab::Fleet),
            '2' => Some(AppTab::Settings),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            AppTab::Fleet => "Fleet",
            AppTab::Settings => "Settings",
        }
    }

    fn digit(self) -> char {
        match self {
            AppTab::Fleet => '1',
            AppTab::Settings => '2',
        }
    }
}

/// Button chip text shared by draw and hit-test (`[ 1 Fleet ]`).
fn tab_chip(tab: AppTab) -> String {
    format!("[ {} {} ]", tab.digit(), tab.label())
}

/// Column → tab for the tab row (chips start at x=0, one-space gaps → `None`).
pub fn tab_at_column(x: u16) -> Option<AppTab> {
    let mut col: u16 = 0;
    for tab in AppTab::ALL {
        let w = tab_chip(tab).len() as u16;
        if x >= col && x < col + w {
            return Some(tab);
        }
        col = col.saturating_add(w).saturating_add(1);
    }
    None
}

/// Tab chips, then `trailing` (the Fleet state legend) on the same row.
pub fn draw_tab_bar(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    active: AppTab,
    trailing: Vec<Span<'static>>,
) {
    let spans: Vec<Span> = AppTab::ALL
        .iter()
        .flat_map(|tab| {
            let style = if *tab == active {
                Style::default()
                    .fg(CLR_PANEL)
                    .bg(CLR_ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(CLR_MUTED)
            };
            [Span::styled(tab_chip(*tab), style), Span::raw(" ")]
        })
        .chain(trailing)
        .collect();
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

pub fn help_for_tab(tab: AppTab, settings_dirty: bool) -> String {
    match tab {
        AppTab::Fleet => fleet_footer(),
        AppTab::Settings if settings_dirty => format!("{SETTINGS_FOOTER}  (unsaved)"),
        AppTab::Settings => SETTINGS_FOOTER.into(),
    }
}

pub fn cycle_group_by(g: GroupBy) -> GroupBy {
    match g {
        GroupBy::Project => GroupBy::Cwd,
        GroupBy::Cwd => GroupBy::Agent,
        GroupBy::Agent => GroupBy::GroupPath,
        GroupBy::GroupPath => GroupBy::None,
        GroupBy::None => GroupBy::Project,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_digits() {
        assert_eq!(AppTab::from_digit('1'), Some(AppTab::Fleet));
        assert_eq!(AppTab::from_digit('2'), Some(AppTab::Settings));
        for c in ['3', '4', '5', '9'] {
            assert_eq!(AppTab::from_digit(c), None);
        }
    }

    #[test]
    fn tab_at_column_hits_and_gaps() {
        // [ 1 Fleet ]=11, gap, [ 2 Settings ]=14.
        assert_eq!(tab_at_column(0), Some(AppTab::Fleet));
        assert_eq!(tab_at_column(10), Some(AppTab::Fleet));
        assert_eq!(tab_at_column(11), None);
        assert_eq!(tab_at_column(12), Some(AppTab::Settings));
        assert_eq!(tab_at_column(25), Some(AppTab::Settings));
        assert_eq!(tab_at_column(26), None);
        assert_eq!(tab_at_column(200), None);
    }

    #[test]
    fn group_by_cycles() {
        assert_eq!(cycle_group_by(GroupBy::Project), GroupBy::Cwd);
        assert_eq!(cycle_group_by(GroupBy::None), GroupBy::Project);
    }
}

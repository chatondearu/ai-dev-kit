//! The one table of glyphs the TUI draws, each with a Unicode and an ASCII form
//! (`[ui] ascii_icons`, see `cdamux/DESIGN.md`). Borders and punctuation are not glyphs.

use std::cell::Cell;

/// Every ASCII form is one column wide, so layouts do not move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Idle,
    Working,
    NeedsInput,
    Blocked,
    Done,
    Error,
    Dormant,
    Orch,
    Queued,
    Running,
    Stale,
    Worker,
    WorkerIdle,
    Run,
    Project,
    Expanded,
    Collapsed,
    Selected,
    Nested,
    Warning,
    Inbox,
    ArrowHead,
    Arrow,
    Dropdown,
    Pointer,
    Cursor,
    /// Pending CI checks, and a cut name.
    Pending,
}

impl Glyph {
    pub const ALL: [Glyph; 27] = [
        Self::Idle, Self::Working, Self::NeedsInput, Self::Blocked, Self::Done, Self::Error,
        Self::Dormant, Self::Orch, Self::Queued, Self::Running, Self::Stale, Self::Worker,
        Self::WorkerIdle, Self::Run, Self::Project, Self::Expanded, Self::Collapsed,
        Self::Selected, Self::Nested, Self::Warning, Self::Inbox, Self::ArrowHead, Self::Arrow,
        Self::Dropdown, Self::Pointer, Self::Cursor, Self::Pending,
    ];

    /// `(unicode, ascii)`.
    pub const fn forms(self) -> (char, char) {
        match self {
            Self::Idle => ('○', 'o'),
            Self::Working => ('●', '*'),
            Self::NeedsInput => ('◆', '!'),
            Self::Blocked => ('⊘', '#'),
            Self::Done => ('✓', '+'),
            Self::Error => ('✗', 'x'),
            Self::Dormant => ('◌', '~'),
            Self::Orch => ('◎', '@'),
            Self::Queued => ('·', '.'),
            Self::Running => ('◎', '@'),
            Self::Stale => ('◌', '~'),
            Self::Worker => ('⚙', '&'),
            Self::WorkerIdle => ('·', '.'),
            Self::Run => ('◈', '%'),
            Self::Project => ('◇', '='),
            Self::Expanded => ('▼', 'v'),
            Self::Collapsed => ('▶', '>'),
            Self::Selected => ('▸', '>'),
            Self::Nested => ('└', '`'),
            Self::Warning => ('⚠', '^'),
            Self::Inbox => ('✉', 'm'),
            Self::ArrowHead => ('▶', '>'),
            Self::Arrow => ('→', '>'),
            Self::Dropdown => ('▾', 'v'),
            Self::Pointer => ('›', '>'),
            Self::Cursor => ('█', '_'),
            Self::Pending => ('…', '.'),
        }
    }

    /// The form in effect on this thread.
    pub fn ch(self) -> char {
        let (unicode, ascii) = self.forms();
        if ASCII.get() {
            ascii
        } else {
            unicode
        }
    }
}

thread_local! {
    // Per thread: every TUI builds and draws its text on its main thread, and parallel
    // tests cannot leak the setting into each other.
    static ASCII: Cell<bool> = const { Cell::new(false) };
}

pub fn set_ascii_icons(on: bool) {
    ASCII.set(on);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_has_both_forms() {
        for g in Glyph::ALL {
            let (unicode, ascii) = g.forms();
            assert!(!unicode.is_ascii() && ascii.is_ascii_graphic(), "{g:?}");
            assert_eq!(g.ch(), unicode);
        }
        set_ascii_icons(true);
        assert!(Glyph::ALL.iter().all(|g| g.ch().is_ascii()));
        set_ascii_icons(false);
    }

    /// Session and node states stay distinct from each other in ASCII.
    #[test]
    fn ascii_states_differ() {
        use Glyph::*;
        for set in [
            &[Idle, Working, NeedsInput, Blocked, Done, Error, Dormant, Orch][..],
            &[Queued, Running, Done, Error, Blocked, Stale][..],
        ] {
            let chars: std::collections::HashSet<char> = set.iter().map(|g| g.forms().1).collect();
            assert_eq!(chars.len(), set.len());
        }
    }
}

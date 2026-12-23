//! Named colour roles for the TUI (see `cdamux/DESIGN.md`).
//!
//! Values come from the `:root` tokens of the 2026-12-19 UI prototype. Call sites use a role
//! function, never a raw `Color`. Truecolor terminals get the exact RGB, 256-colour ones the
//! nearest xterm index, others a fixed ANSI colour; decided once at start-up.

// The full role set is the design contract; not every role has a call site yet, and `badge()` is
// for new widgets (the PR/issue badges keep their text, so they stay plain spans).
#![allow(dead_code)]

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Bg,
    Panel,
    Line,
    Text,
    Muted,
    Accent,
    Ok,
    Warn,
    Bad,
    Sel,
    Proj,
    Idle,
    Hover,
    InputBg,
    Scrim,
    ModalBg,
}

/// Prototype hex values; `Idle`, `Hover` and `Scrim` have no prototype token and keep their old look.
pub(crate) const fn rgb(role: Role) -> (u8, u8, u8) {
    match role {
        Role::Bg | Role::InputBg => (0x0f, 0x11, 0x15),
        Role::Panel | Role::ModalBg => (0x14, 0x17, 0x1d),
        Role::Line => (0x2a, 0x2f, 0x3a),
        Role::Text => (0xd6, 0xda, 0xe3),
        Role::Muted => (0x7b, 0x82, 0x94),
        Role::Accent => (0x7a, 0xa2, 0xf7),
        Role::Ok => (0x9e, 0xce, 0x6a),
        Role::Warn => (0xe0, 0xaf, 0x68),
        Role::Bad => (0xf7, 0x76, 0x8e),
        Role::Sel => (0x23, 0x2a, 0x3a),
        Role::Proj => (0xbb, 0x9a, 0xf7),
        Role::Idle => (92, 101, 120),
        Role::Hover => (55, 62, 78),
        Role::Scrim => (10, 12, 16),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Depth {
    True,
    Indexed,
    Ansi,
}

/// What the terminal announces: `COLORTERM` for truecolor, a `256color` `TERM` for 256, else 16.
fn depth_of(colorterm: Option<&str>, term: Option<&str>) -> Depth {
    match (colorterm, term) {
        (Some("truecolor" | "24bit"), _) => Depth::True,
        (_, Some(t)) if t.contains("256color") => Depth::Indexed,
        _ => Depth::Ansi,
    }
}

fn depth() -> Depth {
    static DEPTH: OnceLock<Depth> = OnceLock::new();
    *DEPTH.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        depth_of(var("COLORTERM").as_deref(), var("TERM").as_deref())
    })
}

/// The 16-colour table. `sel` is bright black, so `muted` and `idle` are light grey to stay
/// readable on a selected row.
fn ansi(role: Role) -> Color {
    match role {
        Role::Bg | Role::InputBg | Role::Panel | Role::ModalBg | Role::Scrim => Color::Black,
        Role::Line | Role::Sel | Role::Hover => Color::DarkGray,
        Role::Text => Color::White,
        Role::Muted | Role::Idle => Color::Gray,
        Role::Accent => Color::LightBlue,
        Role::Ok => Color::LightGreen,
        Role::Warn => Color::LightYellow,
        Role::Bad => Color::LightRed,
        Role::Proj => Color::LightMagenta,
    }
}

/// Nearest xterm-256 index (6×6×6 cube or grey ramp) for an RGB colour.
pub(crate) fn nearest_256((r, g, b): (u8, u8, u8)) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| -> usize {
        (0..6).min_by_key(|&i| (STEPS[i] - i32::from(v)).abs()).unwrap_or(0)
    };
    let (ri, gi, bi) = (near(r), near(g), near(b));
    let cube = (STEPS[ri], STEPS[gi], STEPS[bi]);
    let cube_idx = 16 + 36 * ri + 6 * gi + bi;

    let avg = (i32::from(r) + i32::from(g) + i32::from(b)) / 3;
    let gi = ((avg - 8 + 5) / 10).clamp(0, 23);
    let grey = 8 + 10 * gi;

    let dist = |c: (i32, i32, i32)| {
        (c.0 - i32::from(r)).pow(2) + (c.1 - i32::from(g)).pow(2) + (c.2 - i32::from(b)).pow(2)
    };
    if dist((grey, grey, grey)) < dist(cube) {
        (232 + gi) as u8
    } else {
        cube_idx as u8
    }
}

fn color_for(role: Role, depth: Depth) -> Color {
    let (r, g, b) = rgb(role);
    match depth {
        Depth::True => Color::Rgb(r, g, b),
        Depth::Indexed => Color::Indexed(nearest_256((r, g, b))),
        Depth::Ansi => ansi(role),
    }
}

pub(crate) fn role(r: Role) -> Color {
    color_for(r, depth())
}

macro_rules! roles {
    ($($name:ident => $role:ident),* $(,)?) => {
        $(pub(crate) fn $name() -> Color { role(Role::$role) })*
    };
}

roles! {
    bg => Bg, panel => Panel, line => Line, text => Text, muted => Muted, accent => Accent,
    ok => Ok, warn => Warn, bad => Bad, sel => Sel, proj => Proj, idle => Idle,
    hover => Hover, input_bg => InputBg, scrim => Scrim, modal_bg => ModalBg,
}

/// Badge: filled = reversed role colour, outlined = `[ text ]` in the role colour.
pub(crate) fn badge(text: &str, role_color: Color, filled: bool) -> Span<'static> {
    if filled {
        Span::styled(
            format!(" {text} "),
            Style::default().fg(role_color).add_modifier(Modifier::REVERSED),
        )
    } else {
        Span::styled(format!("[ {text} ]"), Style::default().fg(role_color))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truecolor_values_match_prototype() {
        let hex = |r: Role| {
            let (a, b, c) = rgb(r);
            format!("#{a:02x}{b:02x}{c:02x}")
        };
        for (r, want) in [
            (Role::Bg, "#0f1115"),
            (Role::Panel, "#14171d"),
            (Role::Line, "#2a2f3a"),
            (Role::Text, "#d6dae3"),
            (Role::Muted, "#7b8294"),
            (Role::Accent, "#7aa2f7"),
            (Role::Ok, "#9ece6a"),
            (Role::Warn, "#e0af68"),
            (Role::Bad, "#f7768e"),
            (Role::Sel, "#232a3a"),
            (Role::Proj, "#bb9af7"),
        ] {
            assert_eq!(hex(r), want, "{r:?}");
            assert_eq!(color_for(r, Depth::True), Color::Rgb(rgb(r).0, rgb(r).1, rgb(r).2));
        }
    }

    #[test]
    fn nearest_256_known_pairs() {
        assert_eq!(nearest_256((255, 0, 0)), 196);
        assert_eq!(nearest_256((0, 0, 0)), 16);
        assert_eq!(nearest_256((0x7a, 0xa2, 0xf7)), 111);
    }

    #[test]
    fn surfaces_stay_distinct_in_256() {
        let idx = |r| nearest_256(rgb(r));
        assert_ne!(idx(Role::Bg), idx(Role::Panel));
        assert_ne!(idx(Role::Panel), idx(Role::Sel));
        assert_ne!(idx(Role::Bg), idx(Role::Sel));
    }

    #[test]
    fn fallback_uses_indexed_colors() {
        assert!(matches!(color_for(Role::Text, Depth::Indexed), Color::Indexed(_)));
    }

    #[test]
    fn depth_follows_the_environment() {
        assert_eq!(depth_of(Some("truecolor"), Some("xterm")), Depth::True);
        assert_eq!(depth_of(Some("24bit"), None), Depth::True);
        assert_eq!(depth_of(None, Some("tmux-256color")), Depth::Indexed);
        assert_eq!(depth_of(Some("yes"), Some("xterm-256color")), Depth::Indexed);
        assert_eq!(depth_of(None, Some("xterm")), Depth::Ansi);
        assert_eq!(depth_of(None, None), Depth::Ansi);
    }

    #[test]
    fn sixteen_colours_keep_states_and_selection_apart() {
        let c = |r| color_for(r, Depth::Ansi);
        let states = [c(Role::Ok), c(Role::Warn), c(Role::Bad), c(Role::Accent)];
        for (i, a) in states.iter().enumerate() {
            assert!(!states[i + 1..].contains(a), "{a:?} used twice");
        }
        assert_ne!(c(Role::Sel), c(Role::Bg));
        for r in [Role::Text, Role::Muted, Role::Idle] {
            assert_ne!(c(r), c(Role::Sel), "{r:?} vanishes on the selected row");
        }
    }

    #[test]
    fn badge_shapes() {
        let f = badge("PR#1", Color::Red, true);
        assert!(f.style.add_modifier.contains(Modifier::REVERSED));
        assert_eq!(badge("PR#1", Color::Red, false).content, "[ PR#1 ]");
    }

    /// No raw `Color::` outside this file: slices that add widgets must use a role.
    #[test]
    fn no_raw_colors_outside_theme() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let needle = ["Color", "::"].concat();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs")
                && path.file_name().is_some_and(|n| n != "theme.rs")
            {
                let src = std::fs::read_to_string(&path).unwrap();
                assert!(!src.contains(&needle), "raw colour in {}", path.display());
            }
        }
    }
}

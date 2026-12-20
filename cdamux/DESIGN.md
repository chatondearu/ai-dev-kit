# cdamux TUI design system

Target look: the prototype [`cdamux-ui-review-2026-12-19.html`](../foam/research/cdamux-ui-review-2026-12-19.html)
and its `after-*` screenshots ([`cdamux-ui-review-shots/`](../foam/research/cdamux-ui-review-shots/README.md),
e.g. `after-global-1440.png`). The TUI takes the **hierarchy** (what is loud, what is quiet), not the pixels.
Source of the rules: [research §7](../foam/research/cdamux-ui-review-2026-12-19.md). Dark terminals only.

Code: `crates/cdamux-cli/src/theme.rs`. Call sites use a role function (`theme::accent()`), never a raw `Color::`
(a unit test fails on one).

## Colour roles

| Role | Hex (prototype token) | Use |
| ---- | --------------------- | --- |
| `bg` | `#0f1115` (`--bg`) | screen base, text-field fill (`input_bg`) |
| `panel` | `#14171d` (`--panel`) | panel and modal surface (`modal_bg`) |
| `line` | `#2a2f3a` (`--line`) | hairlines, dim borders |
| `text` | `#d6dae3` (`--text`) | body text |
| `muted` | `#7b8294` (`--muted`) | labels, paths, hints |
| `accent` | `#7aa2f7` (`--accent`) | focus, active tab, links, issue badge |
| `ok` | `#9ece6a` (`--ok`) | working, open PR |
| `warn` | `#e0af68` (`--warn`) | needs you (ask, stuck), key in the key-hint footer |
| `bad` | `#f7768e` (`--bad`) | error |
| `sel` | `#232a3a` (`--sel`) | selected row background |
| `proj` | `#bb9af7` (`--proj`) | project names |
| `idle`, `hover`, `scrim` | kept from before | dim state, row hover, modal scrim (no prototype token) |

Rules:

- Status colours (`ok warn bad`) mean status only. Amber (`warn`) means "needs you" only.
- Never colour alone: a status glyph is always next to the colour.
- Depth: truecolor when `COLORTERM` is `truecolor` or `24bit`; otherwise each role maps to the nearest xterm-256
  index. Decided once at start-up. In 256 colours `sel` and `line` may share an index.

## Borders

One style per role: plain panel `┌─┐`; rounded card `╭─╮`; heavy `┏━┓` only for the focus root. Amber border for
ask / stuck, `accent` for focus, `muted` or `line` for context.

## Badges

`theme::badge(text, role_color, filled)`: filled = `Modifier::REVERSED` on the role colour (use for "needs you"),
outlined = `[ text ]` in the role colour. Powerline pill glyphs are optional and not built.

## Status glyphs

`○ ◔ ● ⊘ ◐ ✓ ✗`, same set in Fleet rows and graph nodes, always next to the colour.

## Key-hint footer

One line, generated from `keymap.rs`: key in `warn`, label in `muted`. Truncate with `…`; `?` shows all.

## Density

Three width classes: 80×24, 120×40, 200×50. Card = title + meta + badge row; one row per card below 100 columns.

## Terminal limits

No sub-cell placement (sizes snap to cells). No transparency: "dimmed" is the `DIM` modifier or a darker
foreground. The font is the user's. Light terminals are not supported.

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
- Depth, decided once at start-up: truecolor when `COLORTERM` is `truecolor` or `24bit`; else 256 colours when
  `TERM` contains `256color` (nearest xterm index; `sel` and `line` may share one); else the 16-colour table.

### 16 colours

| Roles | ANSI colour |
| ----- | ----------- |
| `bg`, `panel`, `modal_bg`, `input_bg`, `scrim` | black |
| `line`, `sel`, `hover` | bright black (dark grey) |
| `text` | bright white |
| `muted`, `idle` | white (light grey), so both stay readable on `sel` |
| `accent` | bright blue |
| `ok` | bright green |
| `warn` | bright yellow |
| `bad` | bright red |
| `proj` | bright magenta |

## Borders

One style per role: plain panel `┌─┐`; rounded card `╭─╮`; heavy `┏━┓` only for the focus root. Amber border for
ask / stuck, `accent` for focus, `muted` or `line` for context.

## Badges

`theme::badge(text, role_color, filled)`: filled = `Modifier::REVERSED` on the role colour (use for "needs you"),
outlined = `[ text ]` in the role colour. Powerline pill glyphs are optional and not built.

A Fleet row with a pending ask carries a filled `warn` badge right after its name (`◆ ask 4m`, age of the
oldest unanswered ask); on a narrow tree the name is cut, never the badge. A PR badge ends with its CI
mark: `✓` green, `✗` red, `…` pending, none when unknown.

## Cards and focus graph

`card()` (`graph_view.rs`) draws one node: title (state glyph + title), meta (role · agent or run-file node)
and badges (status, PR with its CI mark, issue). Below 100 columns only the title row. Heavy border for the focus
root only; amber for `needs_input`; muted otherwise. Siblings are `DIM`; the full-screen selection is bold on `sel`.

The `Graph` side tab follows the Fleet selection, `p` pins the focus. Full screen (`g`): `h`/`l` follow an edge,
`j`/`k` stay in the rank, `Enter` jumps to the session, `e` opens the card, `o` the PR or issue. The graph is read
only while visible.

Global view (`v`, default without a focusable selection): one lane per project, header = name in `proj` bold
then non-zero counts (`● n working`, `◆ n ask`, `⊘ n blocked`, `✓ n done`), drawn over crossing edges. Ranks are
shared by all lanes, so a dependency between projects goes left to right. No heavy border unless the Fleet
selection has a card. `f` filters; `+`/`-` picks one of three card sizes (3 rows, 5 rows, 5 rows wide).

## Stuck, cost, events

`⚠ stuck 15m` (amber) is the stuck detector's current verdict: on Fleet rows it replaces the age-only `⚠`, on a
card the status badge, and on a one-row card it leads the title. Cost is muted, one amount per unit, never summed
across units: after the PR on a row, first on a card's meta line. The summary line ends with `today <amounts>`
(UTC day). `r` opens the last 20 events of the row or card, newest last, control characters blanked.

## Glyphs

One table, `crates/cdamux-core/src/glyphs.rs`, gives each glyph the TUI draws a Unicode and a one-column ASCII
form. `[ui] ascii_icons = true` (Settings tab) picks ASCII. A new glyph goes in the table, never inline. A state
glyph is always next to its colour. Borders, the scrollbar and punctuation (`·` `—` `…`, key names such as `↑`)
are not glyphs.

| Glyph | Unicode | ASCII | Glyph | Unicode | ASCII |
| ----- | ------- | ----- | ----- | ------- | ----- |
| idle | `○` | `o` | worker | `⚙` | `&` |
| working | `●` | `*` | idle worker | `·` | `.` |
| needs input | `◆` | `!` | run | `◈` | `%` |
| blocked | `⊘` | `#` | project | `◇` | `=` |
| done | `✓` | `+` | expanded | `▼` | `v` |
| error | `✗` | `x` | collapsed | `▶` | `>` |
| dormant, stale node | `◌` | `~` | selected row | `▸` | `>` |
| orchestrator, running node | `◎` | `@` | nested row | `└` | `` ` `` |
| queued node | `·` | `.` | stale working | `⚠` | `^` |
| inbox | `✉` | `m` | edge arrow, arrow | `▶` `→` | `>` |
| select | `▾` | `v` | pointer | `›` | `>` |
| text cursor | `█` | `_` | | | |

## Key-hint footer

One line, generated from `keymap.rs`: key in `warn`, label in `muted`. Truncate with `…`; `?` shows all.

## Density

Three width classes: 80×24, 120×40, 200×50. Card = title + meta + badge row; one row per card below 100 columns.

## Terminal limits

No sub-cell placement (sizes snap to cells). No transparency: "dimmed" is the `DIM` modifier or a darker
foreground. The font is the user's. Light terminals are not supported.

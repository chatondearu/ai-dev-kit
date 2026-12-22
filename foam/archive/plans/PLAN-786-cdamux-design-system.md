# PLAN-786 — cdamux design system aligned with the 2026-12-19 UI prototype

- **Status**: draft
- **PRD**: none (one PR; source: [`cdamux-ui-review-2026-12-19.md` §7](../../research/cdamux-ui-review-2026-12-19.md))
- **GitHub**: [#786](https://github.com/chatondearu/ai-dev-kit/issues/786)
- **Date**: 2026-12-20
- **Why a plan for one PR**: the card Acceptance is the contract (#764). This plan only holds the token values, the call-site list and the test detail that do not fit a card; it adds no requirement.

## Summary

The prototype [`cdamux-ui-review-2026-12-19.html`](../../research/cdamux-ui-review-2026-12-19.html) and its
screenshots [`cdamux-ui-review-shots/after-*.png`](../../research/cdamux-ui-review-shots/README.md) (PR #739) are
the reference look of the cdamux TUI (owner, 2026-12-20). This slice does three things:

- Writes `cdamux/DESIGN.md`, which names the prototype as the target and turns it into terminal rules.
- Replaces the colour constants copied across the TUI with one `theme.rs` of named roles set to the prototype tokens.
- Adds a `badge()` helper.

The research doc placed this "after slices A–E". It runs first because those slices have no issues yet:
new widgets then use the roles from the start.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-004-cdamux|ADR-004]] | Rust, minimal dependencies: no theme or colour crate |
| [[../../decisions/ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] | Fleet + Settings screens stay. No screen or keymap change in this slice |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `cdamux/DESIGN.md`: target look = the prototype + the `after-*` shots (relative links). Token table (role → prototype hex → use). Rules taken from research §7:
  - status colours only for status, amber only for "needs you";
  - border per role: plain panel, rounded card, heavy only for the focus root;
  - badge shapes, reversed for "needs you";
  - status glyph set `○ ◔ ● ⊘ ◐ ✓ ✗`, always next to the colour;
  - key-hint footer: key in `warn`, label in `muted`, one line;
  - density: the 80×24 / 120×40 / 200×50 width classes;
  - the terminal limits (no sub-cell placement, dimming is `DIM`, the font is the user's).
- Links to `DESIGN.md` from `cdamux/AGENTS.md` (mandatory context), `cdamux/docs/architecture.md` (TUI section) and research §7 ("done in #786").
- `crates/cdamux-cli/src/theme.rs`: roles `bg panel line text muted accent ok warn bad sel proj`, plus the existing `idle`, `hover`, `input_bg`, `scrim` and `modal_bg`, mapped to the nearest prototype token or kept. Values come from the prototype `:root`:
  `--bg:#0f1115 --panel:#14171d --line:#2a2f3a --text:#d6dae3 --muted:#7b8294 --accent:#7aa2f7 --ok:#9ece6a --warn:#e0af68 --bad:#f7768e --sel:#232a3a --proj:#bb9af7`.
- Colour depth: truecolor when `COLORTERM` is `truecolor` or `24bit`. Otherwise every role maps to the nearest xterm-256 index (`Color::Indexed`). The decision is made once at start-up.
- Migrate every raw `Color::` in `cdamux-cli/src` to a role. Today that is about 30 sites in `app_tabs.rs`, `fleet_draw.rs`, `spawn_modal.rs`, `widgets.rs`, `review_tui.rs` and `link_ui.rs`: the duplicated `CLR_*` / `MODAL_*` constants and the named `Color::Cyan` / `Color::Yellow`.
- `badge(text, role, filled) -> Span`: filled = `Modifier::REVERSED` on the role colour, outlined = `[ text ]` in the role colour. Deviation: the existing PR/issue link badges (`fleet_draw.rs` `link_badges`) keep their text and role colour and do not go through `badge()`. Filled pads the text (` PR#12 `) and outlined adds brackets; either moves the golden snapshots, which this plan forbids. `badge()` is for the new widgets of later slices.

### Out of scope

- Removing the Foam/Board tabs, `[open]`, Fleet badges for ask/age, the graph (slices A–E of the research doc).
- A `card()` widget: it belongs to the graph slice (D), which creates the graph cards.
- `[ui] ascii_icons` and powerline pill glyphs (later, if the owner wants them).
- Any layout, keymap or text change: golden snapshots must not move.

## Technical approach

`theme.rs` exposes `pub(crate) fn role(r: Role) -> Color` (or one `Theme` struct built once). Callers use the
role, never `Color::`. The 256 fallback is a pure fn `nearest_256(rgb) -> u8` over the xterm cube
(6×6×6) and the grey ramp. Snapshots capture text only (`test_render.rs`), so colour work is checked by unit
tests on `theme.rs`, not goldens.

## Tasks

- [ ] `theme.rs` with roles, prototype values, the depth detection and `nearest_256`.
- [ ] Replace the `CLR_*`, `MODAL_*` and `OVERLAY_SCRIM` constants and the named colours at every call site. Delete the copies.
- [ ] `badge()` helper (PR/issue badges unchanged, see deviation above).
- [ ] `cdamux/DESIGN.md`, plus the three links (AGENTS.md, architecture.md, research §7).
- [ ] Board card → `in-review` with the PR.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Prototype colours read worse on a light terminal | Out of scope: the prototype is dark-only, as is today's TUI. `DESIGN.md` names it |
| Slices A–E add widgets with raw colours again | A unit test (below) fails on any `Color::` outside `theme.rs` |
| 256-colour mapping makes surfaces collide | Plain `nearest_256` gives bg 233, panel 234, sel 236, line 236. `sel` (a background) and `line` (a foreground) may share an index; the test only requires `bg`, `panel` and `sel` to be distinct |

## Test plan

- [ ] `theme.rs` unit tests: each role's truecolor value equals the prototype hex. `nearest_256` gives known pairs (pure red → 196, `#7aa2f7` → a blue in the cube). The 256 indexes of `bg panel sel` are distinct (`line` may equal `sel`, see Risks).
- [ ] Guard test: scanning `crates/cdamux-cli/src/**/*.rs` (except `theme.rs` and tests) finds no `Color::`.
- [ ] The existing golden snapshots pass unchanged (`cargo test` in `cdamux/`).

## Verification

- [ ] `bash scripts/verify.sh` green.
- [ ] PR body shows one manual look: `cdamux` in a truecolor terminal next to `after-global-1440.png` (or says it was not checked).

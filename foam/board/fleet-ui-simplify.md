---
title: "refactor(cdamux): simplify the Fleet TUI — one Fleet screen + Settings, agents as checkboxes"
status: done
priority: P2
updated: 2026-12-07
---

## Goal

Make the Fleet TUI smaller and clearer without touching the cdamux core
(sessions, workers, msg, orch, board snapshot). Keep the Fleet tree and the
side tabs Preview, Foam, Board, Review, Orch graph. Keep Settings. Drop the
Projects and Sessions top tabs. Move the Agents tab into Settings as one
checkbox per agent kind: checked = offered in the spawn / new-session pickers.

Decision record: [[../decisions/ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] (accepted 2026-12-07).

PR (slice 1): [#498](https://github.com/chatondearu/ai-dev-kit/pull/498) · PR (slice 2): [#499](https://github.com/chatondearu/ai-dev-kit/pull/499) · PR (slice 3): [#500](https://github.com/chatondearu/ai-dev-kit/pull/500)

## Why

Owner direction 2026-12-07: the TUI is handy (fluid, quick session switching)
but not essential; a richer app comes later
([[cdamux-rich-app]]). Today the TUI carries five top tabs, three of which
repeat the Fleet tree or `cdamux doctor`, and a few keys that surprise.

## Inventory (code as of `2af49e5`)

Sources: `cdamux/crates/cdamux-cli/src/{tui,fleet_draw,app_tabs,keymap,board_tab,foam_tab,graph_view,settings_form,spawn_modal}.rs`,
snapshots in `cdamux/crates/cdamux-cli/tests/snapshots/`.

### Screen rows (120x40, `fleet-120x40.txt`)

| Row | Shows | Note |
| --- | ----- | ---- |
| 1 | Tab chips `[ 1 Fleet ] … [ 5 Settings ]`, clickable | Three of five chips go away |
| 2 | `cdamux — fleet` + state legend `○ ● ◆ ⊘ ✓` + `[waiting]` + `group:X` | Title repeats the active `Fleet` chip |
| 3 | Rule | |
| 4–38 | Tree (38 %) │ sidecar (62 %); stacked under 100 cols | |
| 39 | Key footer (trimmed to width, keeps `? help · q quit`) | Context footers replace it, see below |
| 40 | Status line: attention + last action result | |

### Top tabs (`AppTab`)

| Tab | Shows | Overlap | Proposal |
| --- | ----- | ------- | -------- |
| 1 Fleet | Tree projects → sessions → runs/workers/dormant + sidecar | — | **Keep** |
| 2 Projects | Roots + every discovered repo (scroll only, no action) | Roots are in Settings `[projects]`; picking a repo is the New session modal (`n`, "discovered repo"); CLI `cdamux projects` | **Drop** |
| 3 Sessions | Flat tmux session list, Enter jumps to Fleet | Fleet tree with `G` → `group_by none`; CLI `cdamux list` | **Drop** |
| 4 Agents | Read-only `doctor_agent_lines`: roots count, group_by, configured agents, PATH check | Roots/group_by are in Settings; `cdamux doctor` | **Move** into Settings `[agents]` |
| 5 Settings | Form over `config.toml`: sessions, ui, daemon, projects roots | — | **Keep** (+ `[agents]`) → becomes `2` |

### Side tabs (`SideTab`, `Tab` cycles)

| Tab | Shows | Keys while open | Keep |
| --- | ----- | --------------- | ---- |
| Preview | Session chrome (repo/branch/agent/context) + `capture-pane` + composer | `PgUp PgDn [ ]` scroll, `Space` composer | yes |
| Foam | `foam/` tree + note preview (ADR-012) | `t` focus tree, then `FOAM_FOOTER` keys, `m` raw/rendered, `Esc` leave | yes |
| Board | Live projection (ADR-021) for a scope | `j/k` move a highlight, `s` cycle scope | yes |
| Review | PR/issue badges + hint; `Enter` = `Ctrl+R` hunk review | — | yes |
| Orch graph | Orch run graph of the row's repo | — | yes |

Full-screen graph view (`g`) draws the same orch graph as the Orch graph side
tab, with node select / next run / jump (`GRAPH_FOOTER`).

### Popups / overlays

`?` help (grouped keymap, two columns when short) · New session modal (`n`:
path source, branch, worktree, agent, shell, orch, layout) · Rename modal (`m`)
· Settings scalar / root / confirm-delete modals · `x x` and `d d` two-press
confirms on the status line.

### Problems found

1. **Duplicate `n` path.** `tui.rs` opens the New session modal in a special
   branch before tab routing, and the keymap also maps `n` → `Spawn`. Side
   effect: `n` opens the modal from Projects, Sessions, Agents **and Settings**
   (where it is a form), with an empty hint.
2. **Board steals `j/k`.** With the Board side tab open, `j/k/↑/↓` move a card
   highlight that has no action (read-only by design; `Enter` still attaches
   the tree row, not the card), so the Fleet tree can only be moved with the
   mouse.
3. **Context footers drop the way out.** `BOARD_FOOTER` / `FOAM_FOOTER` replace
   the whole footer; the Board one says `? keys` but loses `q quit`.
4. **`G` dirties Settings silently.** `G` cycles `group_by` and sets
   `settings.dirty`; the `(unsaved)` hint only shows on the Settings tab, so a
   later `S` there persists a view toggle by surprise.
5. **Settings saves on `s` and `S`.** Footer says `S save`; lowercase `s` also
   writes the file (and `s` means "Board scope" in Fleet).
6. **Overloaded letters by context.** `m` rename vs Foam raw/rendered; `[ ]`
   preview scroll vs Foam link jump; `Tab` side tab vs next run (graph view) vs
   path mode (modal); `d` dismiss vs Settings delete root. Acceptable as modes,
   but help lists them as flat `View` rows with parenthesised contexts.
7. **Digits beyond the tab count.** `1-5 tabs` in footers/help; Projects empty
   state says "Settings (5)".
8. **Title row repeats the tab.** `cdamux — fleet` next to an active `Fleet`
   chip costs a row.
9. **Agent list mismatch.** Config slots are `cursor, opencode, claude, pi,
   antigravity` (`AgentsConfig`); persisted client names are `claude, cursor,
   opencode, codex, antigravity` (ADR-011). `codex` has no `[agents.codex]`
   slot, `pi` is not a client name. Out of scope here; see Open questions.

## Target layout (120x40)

Fleet (`1`) — tab row and legend merged, one more body row:

```text
[ 1 Fleet ] [ 2 Settings ]   ○ idle ● working ◆ needs ⊘ blocked ✓ done
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 projects → sessions                         │ Preview  Foam  Board  Review  Orch graph
  ▼ ◇ alpha (2 sess · 2 orch) /src/alpha     │┌ session ───────────────────────────────────────────────────────────────┐
▸   ● alpha-main  claude  /src/alpha         ││repo: alpha  │  worktree: main  │  branch: main                         │
    ◆ alpha-42  #42  cursor  /src/alpha      ││agent: claude  │  up: 12m  │  context: 40%  │  tasks: 2/5               │
    ⚙ #7 running  implementing parser        │└────────────────────────────────────────────────────────────────────────┘
    ⊘ #8 blocked  waiting on review          │$ cargo test
  ▶ ◇ beta (0) /src/beta                     │   Compiling alpha v0.1.0
  — unassigned sessions                      │running 3 tests
    ○ scratch  shell  /tmp/scratch           │test parse ... ok
                                             │test render ... ok
                                             │test send ... ok
                                             │warning: unused import `std::collections::HashMap` in src/parser.rs,
                                             │remove it or prefix with an underscore to silence this lint
                                             │test result: ok. 3 passed
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │
                                             │send──────────────────────────────────────────────────────────────────────
                                             │→ alpha-main
j/k nav · Enter attach · n new · m rename · f fork · x kill · d dismiss · o open · Space send · ? help · q quit
<status line>
```

`[waiting]` and `group:X` stay on row 1 after the legend. Board side tab footer
becomes `board: s scope (read-only) · ? help · q quit`; Foam focus keeps its
footer and appends `· ? help · q quit`.

Settings (`2`) — `[agents]` replaces the Agents tab:

```text
[ 1 Fleet ] [ 2 Settings ]
┌ settings ────────────────────────────────────────────────────────────────────────────────────────────────────────────┐
│config: /cfg/cdamux.toml                                                                                              │
│                                                                                                                      │
│[sessions]                                                                                                            │
│› attach_mode = [ mirror ▾ ]                                                                                          │
│  group_by = [ Project ▾ ]                                                                                            │
│                                                                                                                      │
│[ui]                                                                                                                  │
│  preview_max_lines = 80                                                                                              │
│                                                                                                                      │
│[daemon]                                                                                                              │
│  listen_tailnet = [ ]                                                                                                │
│  tailnet_port = 7480                                                                                                 │
│  idle_seconds_for_needs_input = 3                                                                                    │
│                                                                                                                      │
│[projects]                                                                                                            │
│  discover = [ GitOnly ▾ ]                                                                                            │
│  max_depth = 6                                                                                                       │
│  root = src → /src                                                                                                   │
│  + add root                                                                                                          │
│                                                                                                                      │
│[agents]  checked = offered in New session and agent pickers                                                          │
│  default = [ claude ▾ ]                                                                                              │
│  [x] antigravity  agy           MISSING on PATH                                                                      │
│  [x] claude       claude        ok                                                                                   │
│  [x] cursor       cursor-agent  ok                                                                                   │
│  [ ] opencode     opencode      not on PATH                                                                          │
│  [ ] pi           pi            not on PATH                                                                          │
│                                                                                                                      │
│S: save to disk                                                                                                       │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
└──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
j/k move · ←→/Enter change · Space toggle · S save · a add root · d delete root · 1/2 tabs · q quit
<status line>
```

Column 2 is the resolved executable (`resolve_agent_command`, empty `command`
→ id); column 3 is the `doctor_agent_lines` PATH check, coloured as today.

## Agents in Settings — design

- **Source of truth:** the existing `[agents.<id>]` tables of `config.toml`
  (`cdamux_core::AgentsConfig`). No second store, no `[ui]` list.
- **Rows:** one per `AgentsConfig` slot, sorted like `configured_agent_ids`.
- **Checked** = the table exists and `enabled` is not `false`.
  - Check a kind with no table → write `[agents.<id>]` (empty `command`).
  - Uncheck → `enabled = false`; keep `command` / `resume`.
- **Effect:** `configured_agent_ids` skips disabled entries, so the New session
  modal (and its `preferred_spawn_agent_index` default) and the interactive
  agent picker of `cdamux spawn` (`interactive_pick_agent`) stop offering them. Explicit `--agent X` and restore of a dormant session still
  resolve a disabled entry (never strand a session).
- **Guard:** `default` must be checked (`settings_form::validate`); the
  `default` row cycles through checked kinds only. Unchecking the current
  default is refused on the status line.
- **Core touch:** one additive serde field `AgentEntry.enabled: bool`
  (default `true`, omitted when `true`) and one filter line. If the owner wants
  zero core change, ADR-022 lists the fallback (checkbox = table presence).

## Keymap after cleanup

| Group | Key | Action |
| ----- | --- | ------ |
| Navigate | `j/k ↑↓` · `h/l ←→` · `F` · click | row · fold · fold all · select (also with Board open) |
| Sessions | `Enter` | attach / restore |
| | `n` | new session (Fleet only, one code path) |
| | `m` · `f` · `x x` · `d` · `o` | rename · fork · kill/forget · dismiss · open PR/issue |
| | `Space` · `Ctrl+R` | send text · hunk review |
| View | `Tab` | next side tab |
| | `g` | Orch graph full screen (`Tab` next run, `Enter` jump, `g/Esc` back) |
| | `w` · `G` | waiting filter · group_by for this view (not saved) |
| Side tabs | `PgUp PgDn [ ]` (Preview) · `t` then Foam keys (Foam) · `s` scope (Board) · `Enter` (Review) | contextual, own help group |
| App | `1` Fleet · `2` Settings · `?` · `q` / `Ctrl+C` | tabs · help · quit |
| Settings | `j/k` · `←→/Enter` · `Space` · `S` · `a` · `d` | move · change · toggle (bool, agent) · save · add root · delete root |

Removed: digits `3-5`, Board `j/k` highlight, Settings lowercase `s`, `n`
outside Fleet, `G` marking Settings dirty.

## Slices (each ships alone, in this order)

| # | Slice | Scope | Size |
| - | ----- | ----- | ---- |
| 1 | `[agents]` in Settings | `AgentEntry.enabled` + filter in `configured_agent_ids`; Settings rows (checkbox, exe, PATH), `default` guard; Agents tab untouched | M (~½ day) |
| 2 | Two top tabs | Delete Projects/Sessions/Agents tabs (`AppTab`, `draw_projects`, `draw_sessions_list`, `draw_agents`, `flat_sessions`, `handle_*_keys`, wheel branches, per-tab caches); merge title row into the tab row; `1/2 tabs`; docs | S (~2 h, mostly deletion) |
| 3 | Keymap cleanup | Problems 1–7: single `n` path, Board without highlight, footers keep `? help · q quit`, `G` not dirty, Settings `S` only, help group "Side tabs", `g` label | S (~2–3 h) |

Slice 2 needs slice 1 (or the PATH check leaves the TUI). Slice 3 is
independent.

## Tests and snapshots to update

- **Delete** (slice 2): `projects-*`, `sessions-*`, `agents-*` snapshots (9
  files); `app_tabs` tests `sessions_scrollbar_only_when_overflowing`,
  `sessions_list_follows_cursor_both_ways`, `projects_last_row_reachable`;
  `test_render.rs` entries for those three tabs.
- **Regenerate** (`CDAMUX_UPDATE_SNAPSHOTS=1 cargo test`): every snapshot with
  the tab row — `fleet-*`, `fleet-board-*`, `fleet-foam-*`, `fleet-review-*`,
  `fleet-links*-*`, `fleet-orch-graph-*`, `fleet-runs-*`, `fleet-children-*`,
  `fleet-dormant-*`, `fleet-nested-*`, `graph-view-*`, `graph-steps-*`,
  `foam-*-80x24`, `settings-*` (slices 1–2); `help-*` and `fleet-board-*`
  footer (slice 3). `nav-*`, `sidebar-*`, `spawn-modal-*`, `rename-modal-*`
  should not change.
- **Rewrite:** `app_tabs::tab_digits`, `tab_at_column_hits_and_gaps` (two
  chips); `board_tab::board_keys_do_not_include_write` (no `j/k`);
  `keymap::footer_*`, `help_is_grouped_and_complete`.
- **Add:** core `configured_agent_ids` skips `enabled = false`, falls back to
  `default`; Settings toggle round-trip (check absent → table written; uncheck →
  `enabled = false`, `command` kept; uncheck default refused); `n` on Settings
  does not open the modal; `j` on Board tab moves the tree row.

## Acceptance

- [x] Owner accepts or amends [[../decisions/ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] (incl. `enabled` field vs zero-core fallback) — accepted 2026-12-07 (#489), `enabled` field
- [x] Slice 1: Settings shows `[agents]`; toggles persist to `[agents.<id>]`; unchecked kinds vanish from the New session modal and the `cdamux spawn` agent picker
- [x] Slice 2: top row is `[ 1 Fleet ] [ 2 Settings ]` + legend; no Projects/Sessions/Agents code left; `cdamux/docs/architecture.md` (line "full discover list stays on Projects tab") and PRD-41 persona line updated
- [x] Slice 3: problems 1–7 above fixed; `?` help matches the keymap table (Settings keys stay in the Settings footer: no room for a sixth group in the 80x24 overlay)
- [x] `bash scripts/verify.sh` and `cargo test` green per slice; snapshot diffs reviewed (slice 3: `cargo test` green; `verify.sh` stops on a pre-existing macOS `chmod --` failure in `cda-dev` `test_agents.sh`, see #500)

## Open questions

- `codex` is a client name (ADR-011) with no `[agents.codex]` slot; `pi` is a
  slot but not a client name. Adding `codex` to `AgentsConfig` is a core config
  change — separate card if wanted.
- `save_config_to` rewrites the whole file (comments lost) — true today for
  every Settings save; unchanged by this card.

## Notes

Refs: ADR-012 (Foam tab), ADR-014 (navigator — untouched), ADR-021 (Board
tab), PRD-41, PRD-75 (keymap + settings form). Navigator / sidebar
(`nav.rs`, `sidebar.rs`) are out of scope.

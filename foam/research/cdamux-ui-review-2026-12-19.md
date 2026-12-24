# cdamux UI review and redesign proposal — 2026-12-19

Research + prototype only; no product code changed. Prototype:
[`cdamux-ui-review-2026-12-19.html`](cdamux-ui-review-2026-12-19.html) (open it in a browser).

**Method and limits.** The inventory comes from the code (`cdamux/crates/cdamux-cli/src/*`,
`cdamux-core/src/*`, `aitools/templates/tmux*.conf`, `cdamux/config/cdamux.example.toml`) and
PRD-41/72/75/79/83/155/265/315/329/334/482, ADR-027/029/031, the system audit of 2026-12-18.
**No live `tmux capture-pane` was taken**: the worker sandbox denies `tmux`, so nothing below
was checked against a running Fleet. Row-level rendering in `fleet_tree.rs` was not read in full.

**Owner direction (binding, 2026-12-19).** Drop the Board and Foam views; open `foam/`, `board/`
and `.md` files in an external app (default Fluffmind, a setting); spend the freed space on a
global orchestration graph built on the event log / task graph, with a focus mode following the
Fleet selection.

## 1. Inventory of the current UI

### 1.1 Screens

| Screen | What it is | Source | Verdict |
| ------ | ---------- | ------ | ------- |
| App tabs `1 Fleet` · `2 Settings` | Top row, click or digit | `app_tabs.rs` | **keep** |
| Fleet tree (left) | Projects → sessions → orch runs → workers → sub-agents; legend `○ idle ● working ◆ needs ⊘ blocked ✓ done`; `group_by` | `fleet_tree.rs` 1206 LOC, `fleet_draw.rs` | **change**: add PR/check, ask age, cost, stuck badges (§5) |
| Sidecar tab **Preview** | `capture-pane` tail + session chrome box + composer | `fleet_draw.rs`, `session_chrome.rs` | **keep** (default tab) |
| Sidecar tab **Foam** | `foam/**/*.md` tree, rendered/raw, wikilinks, back | `foam_tab.rs` 637, core `foam.rs` 933 | **remove** → open externally (§3) |
| Sidecar tab **Board** | text projection of columns, `s` cycles scope | `board_tab.rs` 124, core `board_index.rs` 990 | **remove** from TUI; keep `cdamux board` CLI + `GET /v1/board` |
| Sidecar tab **Review** | PR/issue badges, `Enter` launches hunk review | `fleet_draw.rs`, `review_tui.rs` 179 | **change**: fold the badges into the Fleet row + Preview chrome; keep `Ctrl+R` hunk review |
| Sidecar tab **Orch graph** + full-screen `g` | Layered DAG of one `runs/<id>.json`, node select, step bar | `graph_view.rs` 404, core `orch_graph*.rs` ≈1440 | **replace** by the event-log graph (§4) |
| Settings form | typed form: `attach_mode`, `group_by`, `preview_max_lines`, daemon, projects, agents | `settings_form.rs` 795 | **keep**, add `[open]` section (§3.3) |
| Spawn modal `n`, rename `m`, help `?` | overlays | `spawn_modal.rs` 972 | **keep** |
| `cdamux nav` (dedicated `cdamux-nav` session, `M-n`) | tree only, hover + click | `nav.rs` 349 | **keep**; it becomes the home of the global graph too (§4.5) |
| `cdamux --pick`, `cdamux sidebar` | skim picker; deprecated join-pane sidebar | `main.rs`, core `sidebar.rs` 156 | keep `--pick`; **remove** `sidebar` (deprecated by PRD-334) |
| tmux popup `M-p` / `C-p` / `M-u` (80%×75%) | opens `cdamux` | `aitools/templates/tmux.conf:33-37` | **keep**; add a graph-focused popup bind (§4.6) |

Removing Foam + Board from the TUI deletes ≈1 400 LOC from `cdamux-cli` plus wiring in `tui.rs`
(state at 306-311/349-351, handlers at 914-980, `maybe_refresh_foam_sidecar` 61-84), `SideTab::{Foam,Board}`,
`FOAM_FOOTER`/`BOARD_FOOTER`, the `s`/`t` keymap rows and their `test_render.rs` snapshots. Core
`foam.rs` has no other consumer once the tab is gone; `board_index.rs` stays (CLI, API, digest).

### 1.2 Keybinds today

| Context | Keys |
| ------- | ---- |
| tmux global | `M-p` / `C-p` / `M-u` Fleet popup · `M-n` navigator (opt-in) · `pane-died` hook reopens popup |
| Fleet navigate | `j/k ↑↓` move · `h/← l/→` collapse/expand · `F` fold all · click select |
| Fleet session | `Enter` attach/restore · `n` new · `m` rename · `f` fork · `x` kill (`x x` forget dormant) · `d` dismiss (`d d` confirm) · `o` open PR/issue · `Space` composer · `Ctrl+R` hunk review |
| Fleet view | `Tab` next sidecar tab · `g` full-screen graph · `w` waiting filter · `G` cycle `group_by` (not saved) |
| Sidecar | Preview `PgUp/PgDn [ ]` scroll · Foam `t m b [ ]` · Board `s` |
| App | `1`/`2` tabs · `?` help · `q` / `Ctrl+C` quit |
| Graph view | `j k h l` node · `Tab` next run · `Enter` jump to session · `g`/`Esc` back |

Foam/Board-only keys (`t`, `m`-in-foam, `b`, `[ ]`-in-foam, `s`) disappear. Gap: **no key to open
something in an external app** and no graph keys outside the full-screen view.

### 1.3 Settings today (`config.toml`)

Form-editable: `[sessions] attach_mode, group_by`; `[ui] preview_max_lines`; `[daemon] listen_tailnet,
tailnet_port, idle_seconds_for_needs_input`; `[projects] discover, max_depth, roots[]`; `[agents] default,
<id>.enabled/command`. Config-only: `[ui] default_mode`, `[worktrees]`, `[orchestrator]`, `[notes]`
(`editor` — the only existing "external app" notion, for the notes file), `[state] retention_days`.
**Add** the `[open]` section of §3.3. `[notes]` is a candidate for removal: PRD-265 replaced the notes sidecar
with the Foam browser (ADR-012), which this review removes in turn.

### 1.4 What exists for opening things externally

Only `link_ui.rs:128-144` `open_target`: `gh pr|issue view N --web`, then `open` (macOS) / `xdg-open`
with a `safe_url` check. OSC 8 hyperlinks on the Review badges (`link_ui::record`). Reuse both: the
new `open_path` goes next to `open_target`.

## 2. What the event log gives the UI

ADR-027 (proposed): one append-only `log/events.jsonl` (journal `v: 2`, `seq`, ULID `id`, `ts`, `type`,
`actor`, `task?/run?/repo?`, `cause?`, `data`); everything else is a projection
(`fold(snapshot, events[cursor..])`). ADR-029: tasks and edges are events; projections `tasks` (the graph),
`board`, `agents`, `inbox`, `cost`, `locks`. ADR-031 (`cdamux run`): a run is a task; `agent.*`, `verify.*`,
`run.*`, `pr`, `lock` events. **Today the TUI reads none of this**: Fleet reads `agents/` + tmux, the graph
reads `runs/*.json`, and `events.jsonl` v1 only carries `msg/status/lifecycle/reply/human/delivered/board.*`.

Events the graph needs (all in audit §5.1):

| Need | Event → field |
| ---- | ------------- |
| Nodes | `task.create` (`id, kind, title, repo, parent?, deps[], tier?`), `task.update` (`status`) |
| Edges | `task.edge` (`from, to, kind: depends\|aggregates\|step`) + `parent` |
| Who runs it | `task.claim` (`agent`), `agent.spawn` (`agent, client, role, parent?, tier, branch?`), `agent.status`, `agent.exit` |
| PR / checks | `pr` (`action, number, checks, mergeable`) |
| Gates | `verify.start/end` (`level, class`), `review.verdict` |
| Blocked / waiting on owner | `msg` `kind=ask` without `msg.ack`/answer (`reply_to`) |
| Cost | `usage` (`unit, amount`) → projection `cost` |
| Contention | `lock` (`merge, heavy, run`), `queue` |
| Liveness | `tool.call`, `agent.turn` timestamps → stuck detection (ADR-031 §6) |

Until ADR-027/029 land (#673, #677), the graph can be fed from the compat caches the ADRs keep:
`proj/runs/<id>.json` (same shape as today, `OrchGraphFile`) and `proj/agents/<id>.json`. So the UI
work is a **reader behind a `GraphSource` seam**: `runs/*.json` now, `cdamux proj tasks` later.

## 3. Fluffmind integration (replaces Foam + Board tabs)

### 3.1 What Fluffmind offers today (read from `/cda/dev/fluffmind`)

- **No `fluffmind://` scheme**, no `CFBundleURLTypes` / document types, no deep link. Native window is
  wry + tao on a fixed `http://127.0.0.1:8788/`.
- **CLI**: bare `fluffmind` = serve + open; `--vault <folder>` makes the folder the single vault (id `default`);
  `--port`, `--open/--no-open`, `--browser`. **No positional path**: `fluffmind foo.md` is a usage error.
- **Single instance** is a health probe (`GET /health` → `"app":"fluffmind"`); the second process runs
  `open <http://host:port/>` and exits, **ignoring its own `--vault` and any path**.
- **Web routes** that work: `/v/<vault>/n/<note-id>` (id = vault-relative path without `.md`),
  `/v/<vault>/graph`, `/v/<vault>/f/…`, `/v/<vault>/tag/…`. No `?note=`; heading anchors (`#h`) are
  preserved by one redirect but **not scrolled to**.
- `.fluffmind.toml` (`vault`, `folder`) is read only by the agent CLI (`fluffmind note …`), never to open a UI.
- A board = any note with frontmatter `kanban-plugin: board|basic`; links are `[[wikilinks]]` and relative `.md`
  links. It also has a graph view (`/v/<vault>/graph`, MCP `get_graph`).
- Commands that work today: `open -a Fluffmind` (app, `/`), `fluffmind --vault <repo>/foam`, and
  `open "http://127.0.0.1:8788/v/<vault>/n/<id>"` (opens the **default browser**, not the native window, and only
  if the folder is already inside a configured vault).

### 3.2 What to add in Fluffmind (separate repo, separate issue)

| # | Addition | Why |
| - | -------- | --- |
| F1 | `fluffmind open <path>[#heading]` — folder or `.md`; resolve the containing vault via `.fluffmind.toml` / configured vaults (refuse `/`, `$HOME`); compute `/v/<vault>/n/<id>#<slug>`; reuse a running instance (`reuse_running` takes a target URL instead of `app_url`) | one stable command for every OS and for cdamux |
| F2 | Route `/open?path=<abs>&heading=<h>` that redirects to `/v/<vault>/n/<id>` and scrolls on `route.hash` in `NotePane` | lets a **browser** opener work without the CLI; also the base of F3 |
| F3 | `fluffmind://open?path=…&heading=…` — `CFBundleURLTypes` + open-url handler (macOS), `x-scheme-handler/fluffmind` in the `.desktop` file (Linux); forward to the running window via `POST /api/system/navigate` + SSE | makes `open fluffmind://…` focus the **native window** |
| F4 | A folder path opens the vault's tree root (or the board note when the folder holds one) | `foam/` and `board/` shortcuts |

Minimum viable: **F1 + F2** (a day or two). F3 is nice-to-have. cdamux must not wait for it: ship with the
fallbacks below.

### 3.3 cdamux side

**Setting** `[open]` in `config.toml`, editable in the Settings form (enum cycle + text field):

```toml
[open]
app = "fluffmind"            # fluffmind | system | custom
custom_command = ""          # used when app = "custom"; {path} {dir} {heading} placeholders
fluffmind_vault = ""         # optional; empty = let `fluffmind open` resolve from .fluffmind.toml
```

Resolution order for `open_path(path, heading?)` (a new fn beside `open_target`, never through a shell):

1. `app = "fluffmind"` and `fluffmind` on PATH → argv `["fluffmind","open",path(#heading)]` (F1).
2. else, macOS → `["open","-a","Fluffmind",path]` (opens the app; path ignored by Fluffmind until F1, so a
   status line says "opened Fluffmind; navigate to <path>"); Linux → `["xdg-open", path]`.
3. `app = "system"` → `open` / `xdg-open <path>` (default `.md` handler; a folder opens in Finder / file manager).
4. `app = "custom"` → argv from `custom_command` split with shlex, placeholders substituted, no shell.

`safe_path` check: the path must resolve (canonicalize) under a project root or the repo's `foam/`; argv, not a
string; never pass user text through `sh -c`.

**UI.** Replace the two tabs by:

- Fleet row actions **`e`** and **`E`** (both unused today; `F` is fold-all): `e` opens the selected session's
  repo `foam/`, `E` opens its `foam/board/`. Both honour `[open] app`.
- Preview chrome box lines are clickable: `foam`, `board`, `PRD-123`, `PLAN-123`, `issue #N`, `PR #N` (OSC 8 +
  mouse click; `o` already opens PR/issue). A `.md` path printed in the Preview (agent output) is matched with
  the existing deep-link matcher from `foam_tab.rs` (#269) **before** that module is deleted — keep that one
  function (`foam_path_in_text`) as `link_ui::md_path_at`.
- Graph nodes (§4) of kind `card`/`issue` get the same `e` / click → their card/PRD/plan in the external app.
- Help footer shows the active app: `e foam → Fluffmind`.

## 4. Orchestration graph

### 4.1 Model (reader of the `tasks` projection)

Node = **task** (`task.create`), with attributes folded from later events:

| Attribute | Source | Rendering |
| --------- | ------ | --------- |
| `kind` | `task.create.kind` (`issue card pr-fix subtask review verify integrate research ops`) | glyph: `▣` issue/card · `◇` subtask · `⎇` pr-fix · `✎` review · `✓` verify · `⊕` integrate |
| `status` | `task.update` (`pending ready claimed running blocked review done failed cancelled`) | colour + icon `○ ◔ ● ⊘ ◐ ✓ ✗ –` |
| agent | `task.claim` + `agent.status` | `claude/medium` badge, working/idle/needs |
| PR | `pr` | `#712 ✓` green · `#712 ✗` red · `#712 …` pending |
| ask | open `msg kind=ask` for that agent | `◆ ask 4m` in warn colour |
| cost | `usage` summed | `$1.84` |
| age / stuck | last `tool.call` / `agent.turn` ts | `12m` · `⚠ stuck 15m` |
| lock | `lock` wait/acquire | `🔒 merge` / `heavy 2/2` |

Edges: `task.edge` `depends` (solid `─▶`), `aggregates` (integrator, `═▶`), `step` (dotted `┈▶`); plus
parent → child (session/run containment) drawn as a bracket, not an arrow. Fleet hierarchy
(orchestrator → worker) is `agent.spawn.parent`, shown as a thin tree line, never mixed with task edges.

**Scope levels (nesting):** `global` → `project` (repo) → `run` (`run.start`) → `task`. Collapsed groups show a
roll-up chip: `● 3 working ◆ 1 ask ✓ 4 done`.

### 4.2 Two modes

| Mode | What | Entry |
| ---- | ---- | ----- |
| **Global** | every non-terminal task of every project/session, plus terminal ones of the last N hours (default 6 h, setting `[graph] done_hours`). Columns = DAG depth left→right, one swim-lane per project. `done` subtrees collapse to a chip. | `g` (default when no Fleet selection) |
| **Focus** | follows the **Fleet selection**. Selected session → its agent → its claimed task(s) become the **root**: layout starts from that node, shows upstream (blockers, 1–2 hops, dimmed) on the left, downstream (dependents, children) on the right, siblings in the same run dimmed. Selected project → project swim-lane; selected orchestrator → all its runs. Selection change re-roots with a 120 ms ease (no jump). | auto-focus is the default when Fleet has a selection; `v` switches mode (§4.4) |

A pinned node (`p`) freezes the focus so scrolling Fleet does not move the graph.

### 4.3 Layout (terminal)

Reuse `orch_graph_layout.rs` (layered, box-drawing, `BOX_H`, `CellClass`) and extend:

- Layering by longest-path depth from sources (global) or from the focus node (focus): BFS two ways, upstream
  negative layers, downstream positive. Ordering within a layer minimises crossings by barycentre (1–2 sweeps; the
  graphs are small, ≤ 150 nodes).
- Node box 2–3 rows: `▣ #701 cdamux-run core` / `● claude/m  #712✓  $1.84  12m`. At narrow width, 1 row:
  `● #701 cdamux-run  #712✓`. Width classes follow the existing 80×24 / 120×40 / 200×50 snapshots.
- Viewport: auto-fit to the pane, then pan (`h j k l`) and zoom levels `1` (chips) / `2` (1 row) / `3` (full box).
  Never wider than the pane without a horizontal scrollbar; long runs wrap into lanes.
- Edges: Unicode box drawing; a crossing uses `┼`; edges of the focus node are bold/bright, others dim.
- Colours from `app_tabs.rs` constants (`CLR_OK/WARN/MUTED/ACCENT`); colour-blind safe: status always has an icon.

### 4.4 Interactions

| Key | Action |
| --- | ------ |
| `g` | full-screen graph (as today); in the sidecar the Graph is tab 2 |
| `Tab` | cycle sidecar tabs: Preview → Graph → Review |
| `v` | in Graph: toggle mode `focus / global` (`G` stays `group_by`) |
| `j k h l` / arrows | move node selection along edges (j/k siblings, h/l upstream/downstream) |
| `Enter` | jump to the node's tmux session (as today); no session → open the task detail popup |
| `e` | open the node's card/PRD/plan in the external app (§3) |
| `o` | open the node's PR (existing `open_target`) |
| `a` | answer: focus the composer on the node's pending ask (existing `reply_to_ask`) |
| `p` | pin / unpin focus |
| `f` | filter: `all / active / blocked+asks / mine` |
| `+` `-` / `1 2 3` | zoom level |
| `r` | show the last 20 events of the node (event-log tail, `cause` chain) |
| `Esc` | back to Fleet |

Mouse: click node = select, double-click = Enter, hover = tooltip line in the footer, wheel = pan.

### 4.5 Where it lives

- Sidecar tab **Graph** (replaces Foam/Board/Orch graph: tabs become **Preview · Graph · Review**), so the
  freed space is not a new column but the whole sidecar: with two fewer tabs the tab strip is clickable (it is
  not today).
- Full-screen `g` view and the `cdamux nav` session gain a "graph below the tree" layout when the terminal is
  ≥ 160 columns: tree 38 cols left, graph fills the rest — the **cockpit layout** (this is PRD-315's "Fleet next
  to the session view", minus the join-pane).
- Same projection exposed as `cdamux graph --json [--focus <agent|task>]` and `GET /v1/graph` for the web UI /
  neomind later (the web already keeps a canvas graph per PRD-155).

### 4.6 Data flow and cost

`GraphSource` trait: `load(scope) -> TaskGraph`. Impl A reads `runs/*.json` + `agents/*.json` (today). Impl B reads
`cdamux proj tasks` (snapshot + tail fold, ADR-027). Refresh by polling the log cursor every 800 ms **only while the
Graph tab is visible** (as `graph_iv` does today), never `gh` on the refresh path: PR/check state arrives as `pr`
events written by the orchestrator/`cdamux run`, not fetched by the TUI. Cost: one tail read per tick; the fold
is cached across ticks.

## 5. Ranked proposals (value vs effort)

Effort: S ≤ ½ day, M 1–2 days, L 3–5 days. Value: owner-visible daily gain.

| # | Proposal | Value | Effort | Depends on |
| - | -------- | ----- | ------ | ---------- |
| 1 | **Remove Foam + Board tabs** (≈1 400 LOC, 2 keymap rows, snapshots); tab strip becomes Preview · Graph · Review, clickable | high (space, focus) | M | none |
| 2 | **External open**: `[open] app` setting + `open_path` + keys `e`/`E` + clickable chrome lines; ships with `open -a`/`xdg-open` fallback | high | S–M | F1 later for exact file |
| 3 | **Fleet row badges**: `◆ ask 4m` (ask waiting on owner, sorted first with `w`), PR + checks `#712✓/✗/…`, age | high | M | PR via `cdamux link` today, `pr` events later |
| 4 | **Event-log graph, focus mode** on Fleet selection (reader on `runs/*.json` first behind `GraphSource`) | high | L | works on caches now; richer after #673/#677 |
| 5 | **Global graph** across all sessions/projects with swim-lanes, roll-up chips, `done_hours` | high | L | #677 (tasks across projects) |
| 6 | **Stuck / liveness badge** `⚠ stuck 15m` from `tool.call`/`agent.turn` (ADR-031 §6 single watchdog) | med-high | M | #673 events `tool.call`, `agent.turn` |
| 7 | **Cost** per session/task/day in the row + footer total `$4.20 today` | medium | M | `usage` events (adapters, #678) |
| 8 | **Top bar summary** (one line): `3 working · 2 asks · 1 blocked · 5 PRs (4✓ 1✗) · $12.4 today` | medium | S | 3, 7 |
| 9 | **Answer an ask from Fleet/Graph** (`a` → composer prefilled with the question) | medium | S | exists (`reply_to_ask`) |
| 10 | Persist `G` (`group_by`) and the graph mode; make `h/l` consistent | low-med | S | none |
| 11 | Delete deprecated `cdamux sidebar` + `sidebar.rs` (156 LOC) and unused `[notes]` | low | S | none |
| 12 | Event tail view (`r`) per node / per session: the "what happened while I was away" timeline the audit §2.4 lists as a gap | medium | M | #673 |

**Keep as is:** Preview + composer, session chrome box, spawn modal, rename/fork/kill/dismiss, `w` waiting
filter, `x x` / `d d` confirms, `cdamux nav` with hover, `M-p` popup, `?` help generated from `keymap.rs`,
Settings form, `Ctrl+R` hunk review.

**Remove:** Foam tab, Board tab, Orch-graph sidecar (replaced), `cdamux sidebar` join-pane, `[notes]` section,
Foam/Board footers and their golden snapshots.

**Change:** Review tab folds into Fleet row + Preview chrome (keep the tab only for the hunk review launch, or
turn it into the `Ctrl+R` action alone — open question 3); `G`/`g` semantics (§4.4); help text shows the open app.

## 6. Suggested slicing (for the owner to turn into issues; not created here)

**Planned 2026-12-23** in [PLAN-1005](../archive/plans/PLAN-1005-cdamux-tui-redesign.md) (epic
[#1005](https://github.com/chatondearu/ai-dev-kit/issues/1005)). The plan wins where it differs from this list;
the answers to section 8 are in [PRD-1005](../archive/prd/PRD-1005-cdamux-tui-redesign.md).

1. **Slice A (M)** — remove Foam/Board tabs + clickable strip (proposal 1) — independent, lands first.
2. **Slice B (S–M)** — `[open]` setting, `open_path`, keys, chrome links (2). Fluffmind issue F1+F2 in parallel.
3. **Slice C (M)** — Fleet badges for ask/PR/age and top summary line (3, 8, 9).
4. **Slice D (L)** — `GraphSource` + focus-mode graph on today's caches (4); snapshot tests at 80×24 / 120×40 / 200×50.
5. **Slice E (L)** — global graph + task-graph reader after #677 (5), liveness (6), cost (7), event tail (12).

## 7. Design system direction

The owner likes the look of the prototype. The Rust TUI (ratatui) will not match it pixel for pixel; this section
lists the **traits worth carrying over** and what a terminal can render. Constants live in `app_tabs.rs`
(`CLR_OK/WARN/MUTED/ACCENT`); a design system means promoting them to one `theme.rs` with named roles.

| Trait in the prototype | Move the ratatui UI toward | Terminal feasibility |
| ---------------------- | -------------------------- | -------------------- |
| **Palette**: dark `#0f1115` base, one accent blue `#7aa2f7`, green/amber/red status, violet for projects | Named roles `bg panel line text muted accent ok warn bad proj sel`; status colours only for status; amber reserved for "needs you" | True color (24-bit) when `COLORTERM=truecolor`; fall back to the nearest ANSI-256 / 16 colour table, same roles. Never rely on colour alone (icon always present, already the rule in §4.3) |
| **Borders**: 1 px hairlines, panels separated by `line` colour, a coloured border = state (accent = focus, amber = ask, dim grey = context) | One border style per role: plain `┌─┐` for panels, rounded `╭─╮` for cards, **heavy `┏━┓` only for the focus root**; amber border for ask/stuck | Box drawing is universal (UTF-8); rounded corners need a font with `╭`, present in every common mono font |
| **Badges** (pills): `◆ ask 4m`, `⚠ stuck 15m`, `PR #88 ✗`, filled when it needs the owner, outlined otherwise | A `badge(text, role, filled)` helper; the ask is a reversed-video span (`Modifier::REVERSED`), others are coloured text in brackets | Reverse video works everywhere; real rounded pills need powerline glyphs (U+E0B6 / U+E0B4), so make them optional (setting) with a `[ ask 4m ]` default |
| **Density**: 12–13 px mono, tight rows, 2–3 line cards, two zoom levels below | Keep the three width classes (80×24 / 120×40 / 200×50); card = title + meta + badge row; one-row card below 100 columns | Fully native: it is the terminal's strength |
| **Status glyphs**: `○ ◔ ● ⊘ ◐ ✓ ✗` | Same set in Fleet rows and graph nodes (the prototype now uses one label and glyph for both) | All are in Unicode *Geometric Shapes* / *Dingbats*; `◔ ◐` can render wide or missing in some fonts, so keep an ASCII fallback table (`o . * x ~ v !`) behind `[ui] ascii_icons` |
| **Key-hint bar** (`<kbd>j/k</kbd> move …`, keys in amber) | A one-line footer generated from `keymap.rs` for the active context; key in `warn`, label in `muted`; never more than one line (truncate with `…`, `?` shows all) | Native; already half there (`FOAM_FOOTER` and `BOARD_FOOTER` go away with those tabs) |
| **Edges**: orthogonal runs that never cross a card, accent colour for the focus root's edges, dashed for `aggregates` | Route like the prototype: vertical runs only in the gutters between columns, long horizontal runs in the row gaps | Box drawing `─│┌┐└┘├┤┬┴┼` for the base; **braille** (`⠁…⣿`, 2×4 dots per cell) or half blocks (`▀▄`) for diagonals and denser lines; dashed = `┄ ┆` or `╌ ╎`. Arrowheads `▶ ◀ ▲ ▼`. Mouse hit-testing stays per cell |

Limits to accept: no sub-cell positioning (card sizes snap to cells), no real transparency (a "dimmed" node is the
`DIM` modifier or a darker foreground, not opacity), no scrollbar chrome beyond a `▐` thumb, and the font is the
user's. Take the **hierarchy** (what is loud, what is quiet), not the pixels.

**Done in [#786](https://github.com/chatondearu/ai-dev-kit/issues/786):** `cdamux/DESIGN.md`, `theme.rs` roles with
truecolor / 256 fallback, and `badge()`. `card()`, `ascii_icons` and the 16-colour table remain.

**Follow-up item (after the current improvement plan, slices A–E in §6):** *Slice F (M)* — extract `theme.rs`
(named colour roles, truecolor with 256/16 fallback, `ascii_icons`), a `badge()` helper and a `card()` widget, then
migrate Fleet rows, Preview chrome and the graph to them. Done when no widget names a raw `Color::` and the three
snapshot widths render with both palettes. Do it **after** slices A–E: those change which widgets exist, and a theme
pass before them would be redone.

## 8. Open questions for the owner

1. **Fluffmind**: OK to open an issue there for F1+F2 (`fluffmind open <path>[#h]`, `/open?path=`)? Until then
   cdamux opens the app, not the file — acceptable for a first ship?
2. **Graph history window**: show terminal tasks of the last 6 h by default? Or only active + failed?
3. **Review tab**: drop it (badges on the row, `Ctrl+R` for hunks) or keep it as a third tab?
4. **Global graph placement**: sidecar tab only, or also the wide "cockpit" layout (tree + graph side by side
   at ≥ 160 columns) as the default of `cdamux nav`?
5. **Cost unit**: USD only, or credits/ACU per client (`usage.unit`)? The audit says clients differ.
6. **`board_index.rs` / `GET /v1/board`**: keep (PRD-482 for phone/neomind) or retire with the tab? Proposed: keep, no TUI.
7. **Pane capture**: should the follow-up run a real `tmux capture-pane` baseline of Fleet before slice A, to
   confirm nothing in this inventory is stale (I could not run `tmux` in the worker sandbox)?

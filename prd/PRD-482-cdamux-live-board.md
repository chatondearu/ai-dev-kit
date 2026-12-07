# PRD-482 — Live Board projection

- **Status**: approved
- **GitHub**: [#482](https://github.com/chatondearu/ai-dev-kit/issues/482)
- **Date**: 2026-12-06
- **Tags**: #product #cdamux

## Problem

Foam git is the kanban (ADR-016), and Fleet already browses that tree (ADR-012).
Neither surface shows that a worker is `working` or `blocked` before foam
catches up. The global `board-index.json` cache does not either: it mirrors
foam columns, not the live agent. A phone or a later neomind console has no
`/v1/*` snapshot of the board.

The owner accepted the throwaway reducer on 2026-12-06. This PRD records that
model. It does not implement it.

## Goals

- [ ] `GET /v1/board` returns one JSON snapshot of the live projection
- [ ] The Fleet sidecar gains a **Board** tab beside Foam, read-only, same Tab cycle
- [ ] `board.card` and `board.scope` are additive types on the existing events feed
- [ ] A later phone or console can consume the snapshot with the same token as other `/v1/*`

## Non-goals

- Neomind Compose or HTML Board (no UI outside Fleet this pass)
- A web `index.html` tab (the dashboard stays Pane / Graph)
- Writing `foam/` from the tab, the API, or the CLI
- Auto-moving foam status because a live agent is `working` or `blocked`
- A second kanban, GitHub Projects, or replacing ADR-016
- Replacing or re-shaping `board-index.json` (it stays the resume cache)
- Rewriting `foam-board.sh` so claim emits events itself
- `GET /v1/events` (the journal stays the local `cdamux events` feed)
- Prototype-only events `board.refresh` and `board.heartbeat`
- Implementing crates in the spec pull request

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Operator in Fleet | Tabs from Foam to Board and sees Ready cards a live worker has already pulled into In progress |
| Orchestrator | A worker `--kind ask` shows that card under Blocked before foam changes |
| Later phone / neomind | `GET /v1/board?scope=orch:<id>` with `X-Cdamux-Token` returns the same snapshot the TUI shows |

## Requirements

### Functional

#### Snapshot

- [ ] `GET /v1/board` and `cdamux board snapshot` return the same JSON object
- [ ] Shape: `{v:1, generated_at, scope, columns, cards, counts}`
- [ ] `generated_at` is RFC3339 UTC
- [ ] `columns` is `["ready", "in-progress", "in-review", "blocked", "done"]` in that order
- [ ] `counts` has those five keys. `cards` lists only cards that landed in a column
- [ ] Each card is `{id, project, title, foam_status, priority, github_issue, pr, live, column}`
- [ ] `id` is `{project}:{slug}`. `project` is the cdamux project name, never a filesystem path
- [ ] `foam_status` is the foam frontmatter status, unchanged by the overlay
- [ ] `live` is `null` or `{worker, orch, status, session}`: agent id, parent orchestrator id (or the agent itself when it is the orchestrator), reader-computed status, tmux session name. No paths
- [ ] `pr` is the agent's cached pull-request number, or `null`. The snapshot does not call `gh`
- [ ] The snapshot is computed on read. It is not a new file under `$CDAMUX_HOME` and it does not overwrite `board-index.json`
- [ ] Cards come from a local parse of each included project's `foam/board` (same project set and Beamy skip as the resume index). `GET` does not `git fetch`
- [ ] `cdamux board` with no subcommand, and `cdamux board refresh`, keep printing and rebuilding the resume index

#### columnOf

`live.status` is the reader-computed status: compute it like `list_workers` (agent record, then `dormant` when the host is not a live tmux session) before `columnOf`.

Apply in this order (the accepted reducer):

1. Live status `blocked` → column `blocked` (beats every foam status, including `done`)
2. Foam `done` → `done`
3. Live status `working` or `idle`: foam `in-review` stays `in-review`; every other foam status, including `ready` and `backlog`, → `in-progress`
4. Else foam `in-review` → `in-review`, foam `in-progress` → `in-progress`, foam `ready` → `ready`
5. Else omit the card. There is no Backlog column

- [ ] Live `needs_input`, `error`, `done`, and `dormant` do not pull a column. `dormant` does not attach. The other three attach as `live` only when they win the tie-break below, and the column still follows foam
- [ ] Foam `blocked_by` does not move a card into `blocked`. That column is the live agent status only
- [ ] Several agents joined to one card: `blocked` wins, else `working`, else `idle`, else any other attached status. Tie-break by agent id
- [ ] Join key this slice: project name plus the agent's cached source issue number equals the card's `github_issue`. No match → `live: null`. Do not invent a card for an agent with no foam card
- [ ] Scope is applied first. The Done column then keeps at most 20 cards whose column is `done`, newest frontmatter `updated` first, then slug. Older done cards stay in foam and are absent from `cards` and from `counts.done`

#### Scope

- [ ] Query `scope` omitted or `global`: every visible card
- [ ] `project:<name>`: `card.project` equals `<name>`
- [ ] `orch:<id>`: `live.orch` equals `<id>` (no live agent → excluded)
- [ ] `session:<id>`: `live.session` equals `<id>` (no live agent → excluded)
- [ ] Any other value, an empty id, or an id containing `/` → `400` with the existing `/v1/*` error envelope. The CLI snapshot exits non-zero and prints one line
- [ ] Missing or wrong `X-Cdamux-Token` → `401`, same rule as every other `/v1/*` route. `POST /v1/board` → `405`

#### Events

- [ ] Journal schema stays `v: 1`. New `type` values are `board.card` and `board.scope`. Old readers ignore unknown types
- [ ] `ts` is unix seconds, like the rest of the feed (the prototype's ISO timestamp is not the wire format)
- [ ] `board.card` fields: `card` (the snapshot id), `column`, `foam_status`, `live`, and `pr` when known. Emit when a trigger changes `foam_status`, the attached live status, or `column`. Do not emit when only `generated_at` changed
- [ ] Triggers: an agent status write, and `cdamux board refresh`. Not `GET /v1/board`
- [ ] `board.scope` fields: `card: null`, `scope`. Emit only when the Fleet Board tab changes scope. Reads do not emit it
- [ ] **Gap:** `foam-board.sh` claim and `set-status` stay git-only. A foam-only edit emits `board.card` on the next board refresh, not at the git commit

#### Fleet

- [ ] Sidecar Tab order becomes Preview → Foam → **Board** → Review → Orch graph. Foam is not removed
- [ ] Board is read-only: no key writes foam, moves a card, or claims work
- [ ] ~~`j` / `k` move the card highlight in column order~~ — dropped by ADR-022 slice 3: `j` / `k` keep moving the Fleet tree; no card highlight. `s`, only while Board is the side tab and no modal is open, cycles scope `global` → `project` → `session` → `orch`, skipping a step that has no id for the selected Fleet row
- [ ] Opening the tab starts at `project:<selected project>` when the row has one, otherwise `global`
- [ ] The header shows the scope and each column count. `?` lists the Board keys
- [ ] No new tab in the web dashboard

### Non-functional

- [ ] Snapshot and event payloads contain no host paths, tokens, or pane text
- [ ] `GET /v1/board` stays on the tailnet bind and Host checks already applied to `/v1/*`
- [ ] Tests use a temp `CDAMUX_HOME` and temp repos. They do not touch the operator's live tmux server

## Related project memory

- ADRs: [[../foam/decisions/ADR-021-cdamux-live-board|ADR-021]], [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]], [[../foam/decisions/ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]], [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]], [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]], [[../foam/decisions/ADR-004-cdamux|ADR-004]], [[../foam/decisions/ADR-015-global-and-nested-orchestrators|ADR-015]]
- Note: [[../foam/architecture/live-board|Live Board]]
- Operator docs to update in the implementation PR (not this spec): `cdamux/docs/tailnet-api.md`, `cdamux/docs/events.md`, `cdamux/docs/dogfood.md`
- Closed siblings, do not reopen: [#265](https://github.com/chatondearu/ai-dev-kit/issues/265) Foam tab, [#407](https://github.com/chatondearu/ai-dev-kit/issues/407) board-index cache, [#403](https://github.com/chatondearu/ai-dev-kit/issues/403) / [#404](https://github.com/chatondearu/ai-dev-kit/issues/404) ADR-016
- Not [#459](https://github.com/chatondearu/ai-dev-kit/issues/459) (run liveness) and not [#273](https://github.com/chatondearu/ai-dev-kit/issues/273) (signal hygiene)

### Confrontation

- **ADR-016** (proposed): foam git stays SoT. This projection reads it and does not write it. `board-index.json` stays a cache with its current schema. GitHub Projects stays unused. The Blocked column is live agent state, not a new foam status.
- **ADR-012** (accepted): the Foam tab remains the read-only `foam/` browser. Board is the next sidecar tab, not a replacement, and adds no write path and no second root.
- **ADR-011** (accepted): live status is the agent record. Events are additive journal types at `v: 1`. The snapshot is not a new store.
- **ADR-019** (accepted): `GET /v1/board` requires `X-Cdamux-Token` like every other `/v1/*` route.
- **ADR-004** / **ADR-015**: local files only; the project set matches `cdamux projects` minus Beamy, same as the resume index.

## Open questions

None. The owner accepted the prototype model on 2026-12-06.

Documented gaps (not questions): claim stays git-only until refresh; join is `github_issue` only; the event feed is not served over HTTP this pass; the Done cap of 20 is the first-pass reading of "Done (recent)" (the reducer itself did not cap).

## Success metrics

- A Ready card with a joined `working` agent appears under In progress while foam still says `ready`
- A joined `blocked` agent appears under Blocked and foam is unmodified
- `GET /v1/board` without the token is `401`; with the token the body matches `cdamux board snapshot`

## Implementation pointer

`plans/PLAN-482-cdamux-live-board.md`

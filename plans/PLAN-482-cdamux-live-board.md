# PLAN-482 — Live Board projection

- **Status**: draft
- **PRD**: [[../prd/PRD-482-cdamux-live-board|PRD-482]]
- **GitHub**: [#482](https://github.com/chatondearu/ai-dev-kit/issues/482)
- **Date**: 2026-12-06

## Summary

Ship a read-only live Board: one projection function, `GET /v1/board`,
additive `board.card` / `board.scope` events, a Fleet sidecar tab beside Foam,
and `cdamux board snapshot`. Foam git stays the kanban. `board-index.json`
stays the resume cache.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-021-cdamux-live-board|ADR-021]] | Projection only. Never write foam from the overlay. Done cap 20. Join on project + `github_issue` |
| [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] | `foam/board` is SoT. Do not change the index schema. Do not call GitHub Projects. Beamy stays skipped. Refresh stays read-only |
| [[../foam/decisions/ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]] | Foam tab stays. Board is a sibling. No write path, no extra root |
| [[../foam/decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | Live status from agent records. Events stay `v: 1` on the journal. No new state file |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | `X-Cdamux-Token` on `GET /v1/board`, same as other `/v1/*` |
| [[../foam/decisions/ADR-004-cdamux|ADR-004]] | Local filesystem only |
| [[../foam/decisions/ADR-015-global-and-nested-orchestrators|ADR-015]] | Project set matches `cdamux projects` minus Beamy |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Pure `columnOf` + scope + Done cap + snapshot object
- Join live agents onto foam cards
- `GET /v1/board` and `cdamux board snapshot`
- `board.card` on status write and board refresh; `board.scope` on Fleet scope change
- Fleet Board tab after Foam
- Operator docs: tailnet API, events feed, dogfood Tab row

### Out of scope

- Neomind UI, web dashboard tab, foam writes, skill rewrite, `GET /v1/events`
- `board.refresh` / `board.heartbeat` events
- Changing `cdamux board` default output or `cdamux board refresh`

## Technical approach

One pure function builds the snapshot from foam cards plus agent records.
HTTP, the CLI, and the TUI call it. Reuse the foam-card parse and the Beamy
skip that board refresh already has. Do not add a second parser or a second
store. Event lines go through the existing journal writer so `cursor` and
`v` stay consistent. Unknown event types stay ignorable.

The implementation PR uses `Closes #482`. This plan's spec PR must not.

## Tasks

- [x] A pure projection maps fixture cards to the PRD `columnOf` table: `blocked` beats foam `done`; `working` or `idle` on `ready` or `backlog` lands in `in-progress`; `working` on `in-review` stays `in-review`; `needs_input` does not pull; a `backlog` card with no qualifying live agent is omitted; foam `blocked_by` alone stays in the foam column; stored `working`, host not live, foam `ready` → not pulled, `live` null
- [x] Scope filter matches `global`, `project:`, `orch:`, and `session:` as in the PRD, and rejects an empty id, a `/` in the id, and any other shape
- [x] Within one scope, Done keeps the newest 20 by `updated` then slug; the 21st done card is absent from `cards` and from `counts.done`
- [x] Snapshot JSON has `v`, `generated_at`, `scope`, `columns`, `cards`, `counts`, and card ids `{project}:{slug}` with no filesystem path in any field
- [x] Agents join only when project name and cached issue number match `github_issue`. An agent with no card does not create one. Two agents: `blocked` beats `working`
- [x] `cdamux board snapshot --scope <spec>` prints that JSON. `cdamux board` and `cdamux board refresh` still read and write only the resume index
- [x] `GET /v1/board` returns that JSON, `401` without the token, `400` on a bad scope, `405` on POST, and does not append a journal line
- [x] An agent status write that changes `foam_status`, live status, or column appends one `board.card` (`v: 1`, unix `ts`). A refresh that sees a foam status change does too. A refresh that changes nothing does not
- [x] Changing the Fleet Board scope appends one `board.scope` with `card: null`. `foam-board.sh` claim still emits nothing; the gap is written in the events doc
- [x] Fleet Tab order is Preview, Foam, Board, Review, Orch graph. Board `j`/`k` moves highlight, `s` cycles scope, no key writes foam, `?` lists the keys. Web dashboard tabs are unchanged
- [x] Tailnet, events, and dogfood docs describe the route, the two event types, the claim gap, and the Tab order
- [x] Tests use a temp state dir and temp repos. `cargo test` and `bash scripts/verify.sh` pass. PR body contains `Closes #482`

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Overlay treated as a second kanban | ADR-021: no foam write; a test that refresh does not commit |
| Index schema drift | Snapshot is a different value. Default `cdamux board` output stays the index |
| Claim invisible until refresh | Documented gap; event fires on the next refresh |
| Cards without `github_issue` never go live | Documented. No slug fuzzy-match this slice |
| Golden TUI snapshots break when the tab is inserted | Update them in the same PR |

## Test plan

Seams: the pure projection; the join; `GET /v1/board` auth and query; the journal append; the Fleet tab does not write foam.

- [x] Table tests for `columnOf`, scope, Done cap, and the join tie-break
- [x] HTTP tests: token, bad scope, POST, body equals the pure snapshot
- [x] Journal tests: status change emits `board.card`; no-op refresh does not; scope change emits `board.scope`; GET does not
- [x] CLI test: snapshot JSON on a temp home; default board command still prints the index
- [x] Render or snapshot test: Board sits after Foam; a key on that tab does not create a foam write

## Verification

- [ ] `cargo test` in cdamux, then `bash scripts/verify.sh`
- [ ] Diff has no write into `foam/board` from the new tab or the GET handler
- [ ] ADR-021 still matches the code; if a rule moved, update the ADR in the same PR

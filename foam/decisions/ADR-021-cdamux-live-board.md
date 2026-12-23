# ADR-021 — Live Board is a projection, not a second kanban

- **Status**: accepted
- **Date**: 2026-12-06
- **Final wording 2026-12-22** ([#764](https://github.com/chatondearu/ai-dev-kit/issues/764)): see [Final wording](#final-wording-2026-12-22). Where older text below differs, that section wins.
- **Amended 2026-12-23**: [[ADR-034-fleet-side-tabs-preview-and-graph|ADR-034]] removes the Fleet Board tab (decision 7 and its mention in the final wording); the projection stays.
- **Tags**: #architecture #cdamux #foam
- **GitHub**: [#482](https://github.com/chatondearu/ai-dev-kit/issues/482)

## Final wording 2026-12-22

1. **The board is a projection, never a store.** Foam cards in git are the record of card
   status ([[ADR-016-foam-first-kanban|ADR-016]]); deleting a projection loses nothing.
2. **`cdamux proj board` is the projection of the `tasks` log**
   ([[ADR-029-task-graph|ADR-029]]): each task joined to its card on `card`. The latest
   `board.card` event gives the column; a task without one takes its column from its status.
3. **The live view adds agent status.** `GET /v1/board`, `cdamux board snapshot` and the
   Fleet Board tab reduce local foam cards plus agent records with `columnOf` (decisions 1
   to 5). They do not read `tasks`.
4. **Views never write foam.** Cards move by `foam-board.sh claim|set-status` and by
   `cdamux board reconcile`, which commits `status`/`updated` lines through a PR.

## Context

Operators cannot see a worker that is `working` or `blocked` until someone
commits a foam status change. ADR-016 keeps `foam/board` as the kanban and
`$CDAMUX_HOME/board-index.json` as a cache. ADR-012 keeps the Fleet Foam tab
as a read-only browser of `foam/`. The owner accepted a throwaway reducer on
2026-12-06 (Fil): live agent state may move the **column** of a projection
before foam catches up, and must not write foam.

The prototype is not in git. It lives at
`$CDAMUX_HOME/global/prototypes/cdamux-live-board.html`.

## Decision

1. **One projection.** `GET /v1/board` and `cdamux board snapshot` compute
   `{v:1, generated_at, scope, columns, cards, counts}` from local foam cards
   plus agent records. Nothing under `$CDAMUX_HOME` stores that snapshot.
   `board-index.json` is unchanged.
2. **columnOf.** `live.status` is the reader-computed status: compute it
   like `list_workers` (agent record, then `dormant` when the host is not
   a live tmux session) before `columnOf`. In order: live `blocked` wins
   over foam; foam `done` stays done unless blocked; live `working` or
   `idle` pulls every non-`in-review` card (including `ready` and
   `backlog`) to `in-progress`, and leaves
   `in-review` in review; otherwise the foam status maps to Ready, In
   progress, or In review. Anything else is omitted. There is no Backlog
   column. Foam `blocked_by` is not the Blocked column.
3. **Done (recent)** is, inside the requested scope, the newest 20 `done`
   cards by frontmatter `updated`, then slug.
4. **Join** this pass is project name plus cached issue number = card
   `github_issue`. No synthetic cards.
5. **Scope** is `global`, `project:<name>`, `orch:<id>`, or `session:<id>`.
6. **Events** `board.card` and `board.scope` are additive `type` values on
   the existing `v: 1` journal. `foam-board.sh` claim stays git-only; refresh
   emits `board.card` when foam changed.
7. **Fleet** gains a Board sidecar tab immediately after Foam. It is
   read-only. The web dashboard gains no tab.
8. **Auth** for `GET /v1/board` is the same `X-Cdamux-Token` as other `/v1/*`.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Write foam status from the live overlay | Fights git as SoT (ADR-016); two writers on one card |
| A second kanban store or a snapshot file that is authoritative | ADR-011 / ADR-016: git is the sync, the index is a cache |
| Reopen the Foam tab (#265) or replace it | ADR-012: Foam browses `foam/`. Board is a sibling |
| Put the Blocked column on foam `blocked_by` | The owner’s reducer keys Blocked off live `blocked` only |
| Serve the event journal as `GET /v1/events` this pass | The feed is already `cdamux events`. The phone needs the snapshot first |
| Copy the HTML prototype into the repo | The tree does not keep throwaway prototypes under the web static assets |

## Consequences

- **Positive**: Fleet and a later phone show in-progress and blocked work before foam moves. Foam history stays the audit log.
- **Negative**: the projection and foam disagree until a human or a worker commits status. Cards with no `github_issue` get no live overlay this pass. Claim is invisible to the feed until refresh.
- **Constraint**: do not “fix” the lag by writing foam from cdamux. Do not treat the snapshot or `board-index.json` as SoT.

## References

- PRD: [[../archive/prd/PRD-482-cdamux-live-board|PRD-482]]
- Plan: [[../archive/plans/PLAN-482-cdamux-live-board|PLAN-482]]
- Note: [[../architecture/live-board|Live Board]]
- [[ADR-011-cdamux-unified-state-model|ADR-011]], [[ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]], [[ADR-016-foam-first-kanban|ADR-016]], [[ADR-019-worker-permission-boundary|ADR-019]]

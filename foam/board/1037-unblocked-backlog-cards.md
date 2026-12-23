---
title: "feat(cda-kanban): cards stay in backlog after their blockers are done"
status: backlog
priority: P2
updated: 2026-12-23
github_issue: 1037
---

**Decision (maintainer, 2026-12-23): option B.** `cdamux board reconcile` reports; it never changes a `backlog` status, a human promotes.

## Goal

A card whose blockers are all `done` can be claimed without a hand edit nobody remembers, or the tooling says that edit is due.

## Evidence

Field report 2026-12-22, checked on main at 6f03eada.

- `foam-board.sh claim` and `cdamux task pick` (card as spec) refuse a card that is not `ready`.
- `cdamux board reconcile` only moves cards to `done`; nothing found promotes or reports an unblocked `backlog` card.
- `list-ready` hides a `ready` card with an open blocker, so a scoped but blocked card can sit in `ready`. `cda-kanban` does not say so.
- On this board, 741, 769, 1007 and 1008 are `backlog` although every card in their `blocked_by` is `done`.

## Options (B chosen)

- **A. Rule only.** A scoped card is `ready` from the start, with `blocked_by`; `backlog` means "not scoped". Documentation, plus a one-time board pass.
- **B. Report.** `board reconcile` lists `backlog` cards with all blockers `done` and a contract section. A human promotes.
- **C. Promote.** `board reconcile --write|--pr` moves them to `ready`. Risk: `cdamux run --watch` then starts a card nobody approved.

## Acceptance

- [ ] The chosen rule is written in `cda-kanban`.
- [ ] A `backlog` card with all blockers `done` is promoted or reported, per that rule (test; not needed for A).
- [ ] A card without `## Goal` and `## Acceptance` (or `## Done when`) is never promoted (test; not needed for A).
- [ ] `bash scripts/verify.sh` green.

---
title: "chore(cdamux): orch-token leftover after #485 (rollout, minors, deferred)"
status: in-review
priority: P1
updated: 2026-12-07
---

## Goal

Finish operator rollout of the orch-token workflow merged in #485 and land the deferred
slices. Do not re-implement GOs 1–7.

## Shipped

PR #485 (`feat(cdamux)` + skills + ADR-018/009/010/016/011), foam #486, issue #278
closed. Review Approved, 0 Critical/Important.

## Acceptance

- [ ] Rebuild/install `cdamux` from `origin/main` on operator hosts **before**
  orchestrators use `worker reap`, `--tier`, `restart --fresh` (old binary: `reap`
  unknown; hooks fail-open if `msg due` missing)
- [x] Owner decision: orch.sh blocked notices that are still `kind=report` (three
  `graph.sh` paths, ADR-020) — keep the 30 min wake, or send `error`?
  **Decided 2026-12-07: `error`** (ADR-020 amendment 2026-12-07).
- [x] Minors if touching the binary: `restore_fresh` does not lift sticky `error`;
  waker process 6 h cap / reboot; document `worker ls` live+status default (`--all`
  for dormant). `restore_fresh` lifts it; the waker limit is documented (no
  supervisor: a design change, left out); `worker ls` help + skill.
- [ ] Deferred (separate slices, not this PR unless trivial):
  `worker spawn --ephemeral`; no-model ack engine (explore/PRD)
- [ ] Do not close #479 as part of this card unless the change is exactly that issue

## Notes

In review: items 2 and 3 in [PR #488](https://github.com/chatondearu/ai-dev-kit/pull/488).

Refs: #485, #486, #278, #273 (parent map), ADR-018/009/010/016/011. Leftovers come from
the #485 independent review comment (three minors + two owner questions).

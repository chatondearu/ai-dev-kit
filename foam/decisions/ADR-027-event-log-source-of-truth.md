# ADR-027 — The event log is the source of truth

- **Status**: accepted (2026-12-31, decision D4; see the amendment below)
- **Date**: 2026-12-18
- **Tags**: #architecture #cdamux #resilience
- **Supersedes**: [[ADR-011-cdamux-unified-state-model|ADR-011]] §2 ("event log only: rejected") and §4 (inbox as the message store)
- **Amends**: [[ADR-018-message-delivery-wake-line|ADR-018]], [[ADR-023-owner-presence-aware-delivery|ADR-023]]

## Context

The 2026-12-18 audit ([[../research/system-audit-2026-12-18|audit]] §2.3, §5.1) found state written in 13 places and reconciled nowhere: 158 agent records and 783 of 813 runs are test fixtures, 37 runs read "running" since November, and no PR, cost or duration field exists. `events.jsonl` is already an append-only journal (flock, cursors, rotation) but it is a notification feed: worker inboxes, `report`, turns and cost are not in it and no projection reads it. ADR-011 rejected "event log only" for costly reads and undefined retention; snapshots and a retention rule answer both.

## Decision

Owner decisions of 2026-12-18:

1. **One log, one append path.** A fact enters the system once, as one line (journal `v: 2`, envelope and types as in audit §5.1) appended through `cdamux log append`. Every Rust writer and `orch.sh` (`lib/log.sh`) use that path. Writers are fail-open (500 ms budget).
2. **Everything else is a projection**: `fold(snapshot, events[cursor..])`. `agents/`, `runs/`, `inbox/` and `proj/` are rebuildable caches.
3. **`inbox/*.jsonl` stays as a cache projection** of `msg` / `msg.ack`, so the waker and hooks keep working unchanged. Every `msg` kind, including `report` and worker inboxes, is journaled. Wake policy is unchanged and computed from the projection.
4. **Retention 30 days plus coverage of open tasks.** A segment is never deleted while the snapshot cursor is older than its last `seq` or while it holds the `task.create` of a non-terminal task. **Snapshot every 500 folded events and per writer.** An expired cursor still exits 3.
5. **Idempotency** by `idem` key kept in `log/idem/` (bucketed by key hash) for the retention window.
6. A `cdamux events --v1` view keeps neomind's v1 feed working for two releases.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep per-entity files as the store, journal as a side feed (ADR-011 today) | Thirteen stores, no reconciliation; the audit's root cause 4 |
| Waker reads the log directly, inbox files deleted now | Larger blast radius in one slice; the cache keeps hooks and tests unchanged |
| Size-bounded retention only | Could drop the `task.create` of a live task |
| SQLite as the store | A file log is greppable, tailable over the tailnet and matches Codex / OpenHands precedents; revisit only if projection cost grows |

## Consequences

- **Positive**: one place to replay what happened; fixtures cannot hide in state dirs; UIs become readers.
- **Negative**: a second code path to maintain until all writers are migrated; a corrupt snapshot costs a full fold (rebuildable).
- **Constraint**: additive fields never bump `v`; unknown event types are ignored by readers.

## Amendment 2026-12-31: accepted, and when the v1 log ends (D4)

Maintainer decision D4 of the [[../plans/PLAN-factory-throughput|factory plan]]. This ADR is accepted.

The v1 log (the `v: 1` `events.jsonl` feed and its `cdamux events --v1` view) **ends when its outside readers have moved to v2**. The known one is neomind's feed. Until then both keep working. This condition replaces the "two releases" of decision 6. No date is set; ending the v1 log is slice 6.4 of the plan, which is not approved yet.

## References

- Issue [#673](https://github.com/chatondearu/ai-dev-kit/issues/673), plan [[../archive/plans/PLAN-673-event-log-v2|PLAN-673]], PRD [[../prd/PRD-cdamux-single-source-of-truth|PRD]]
- `cdamux/docs/events.md`, `cdamux/crates/cdamux-core/src/{events,state,msg}.rs`

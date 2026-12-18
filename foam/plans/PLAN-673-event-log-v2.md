# PLAN-673 — Event log v2 and single append path

- **Status**: draft
- **PRD**: [[../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **GitHub**: [#673](https://github.com/chatondearu/ai-dev-kit/issues/673)
- **Date**: 2026-12-18

## Summary

Journal `v: 2` under `$CDAMUX_HOME/log/`, one `cdamux log append` path, `proj/snapshot.json` with `cdamux proj`, and `orch.sh` writing through `lib/log.sh`. Design: audit §5.1, rows 1–3 of §7.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | One append path; caches rebuildable; inbox file stays as cache; retention 30 d + open tasks; snapshot per 500 events and per writer |
| [[../decisions/ADR-018-message-delivery-wake-line|ADR-018]] | Wake line and hook hand-over unchanged |
| [[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] | Digest-first wakes unchanged; `report` never wakes alone |

## Scope

### In scope

- `cdamux log append`, segments, `idem.jsonl`, torn-line skip; `proj` snapshot and fold; `events --v1`.
- Rust writers migrated to the one path; `msg`, `msg.ack`, `report`, worker inboxes journaled.
- `skills/core/cda-dev/scripts/lib/log.sh` (~40 lines) for rows 1–3.
- `cdamux/docs/events.md` documents `v: 2` and `--v1`.

### Out of scope

`task.*` commands, `digest` v2 (slice 5); removing legacy files (symlinks stay two releases).

## Technical approach

`cdamux-core/src/events.rs` gains the appender (flock on `log/events.lock`, `seq` assigned under the lock, one `write(2)`); `state.rs::update_locked`, `msg.rs::append_message`, lifecycle and links call it. `proj.rs` folds into `proj/snapshot.json` and rewrites the cache files in the old shape. Migration: first run copies `events.jsonl` v1 into `log/` and symlinks the old path.

## Tasks

- [ ] Appender + `cdamux log append` CLI with idempotency; concurrency test.
- [ ] Event envelope and types (audit §5.1 table) as Rust enums; unknown types ignored.
- [ ] Segment sealing (8 MiB or UTC day) and retention (30 d + coverage).
- [ ] `proj` fold + snapshot (500 events and per writer) + cache writers for `agents/`, `inbox/`, `runs/`.
- [ ] Migrate Rust writers; journal `report` and worker inbox lines.
- [ ] `events --v1` view and fixtures.
- [ ] `lib/log.sh` in orch.sh for `cdamux state` / `msg` call sites.
- [ ] Update `cdamux/docs/events.md`.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Lock contention from many hooks | 500 ms budget, fail open; fold cost bounded by snapshots |
| Cache shape drift breaks Fleet / waker | Golden fixtures of the old shapes |
| Torn line corrupts a segment | Readers skip; writer starts on its own line |

## Test plan

- [ ] N concurrent appenders: strictly increasing `seq`, no duplicate `idem`.
- [ ] Delete `proj/` and caches, rebuild, compare with fixtures.
- [ ] Retention never removes a segment holding an open `task.create`.
- [ ] An `orch.sh` dry run leaves `run.start` / `agent.spawn` / `msg` events.

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] ADR-027 moved to accepted on merge; ADR-011 marked superseded in part

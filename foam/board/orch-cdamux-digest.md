---
title: "feat(cdamux): `cdamux digest` — one ≤ 1 KB read of live workers, unread counts and due asks (ADR-023 slice 3)"
status: in-review
priority: P1
updated: 2026-12-07
---

## Goal

`cdamux digest [--agent <id>]` prints at most 1 KB: one line per live worker
of the caller (name, status, age, last message kind and age, PR number and
state when recorded), unread counts by kind, due asks with ids. Reads
`agents/` and `inbox/` plus the cached `pr` field; writes nothing. The skill's
Status turn uses it instead of `worker ls` + `board refresh` (dispatch turns
keep `board refresh`); [[orch-human-turn-digest]] reuses its counts.

Decision: [[../decisions/ADR-023-owner-presence-aware-delivery|ADR-023]] rule 4
(owner GO 2026-12-07, card [[orch-v2-decision]] line 5.1). Study:
[[../research/orchestration-v2|orchestration-v2]] § 5 slice 3, § 6.3 F4 / F10.
Size S/M. Ships alone.

## Acceptance

- [x] Golden-output test on a fixture home (`digest.rs` `golden_fixture_home`,
      CLI smoke `worker_cli.rs` `digest_lists_recorded_workers_and_acks_nothing`)
- [x] F4: fixture with a live, a dormant and a reaped worker → the first two
      listed with age and liveness, the reaped one absent
- [x] F10: size cap test (≤ 1 KB); truncation keeps due asks first
- [x] Skill `cda-orchestrator`: Turn budgets table updated; rule "spawn only
      after `digest`" (membership comes from records, never from memory)
- [x] `bash scripts/verify.sh` green for this diff (PR
      [#495](https://github.com/chatondearu/ai-dev-kit/pull/495) names four
      pre-existing macOS `chmod --` failures in `cda-dev` tests)

## Notes

- Text twin of the Board side tab `orch:<id>` scope (ADR-021); no new tab, no
  cdamux write into foam.

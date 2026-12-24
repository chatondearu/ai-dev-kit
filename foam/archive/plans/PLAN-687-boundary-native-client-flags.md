# PLAN-687 — Native client sandbox flags stacked in the boundary (macOS-testable part)

- **Status**: ready
- **PRD**: [[../../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 3]]
- **Card**: [[../../board/687-boundary-native-client-flags|687]]
- **GitHub**: [#687](https://github.com/chatondearu/ai-dev-kit/issues/687)
- **Follow-up**: [[../../board/741-boundary-native-flags-live-checks|741]] · [#741](https://github.com/chatondearu/ai-dev-kit/issues/741) (live per-client checks, owner-run)
- **Blocked by**: #685 (merged, PR #710)
- **Merge order**: #686 first, then #687 rebases (both edit `worker.rs` and `client-parity.md`), #741 later, in the final QA (PLAN-674)
- **Date**: 2026-12-19

## Summary

ADR-028 decision 2: a client's native sandbox runs inside the cdamux sandbox. #685 deliberately did not add native flags (Codex runs `--sandbox danger-full-access` because its own Seatbelt cannot nest). Each flag is UNVERIFIED in PLAN-674. This slice is the part a worker can finish and test on macOS without client logins: rendering, deny patterns, `Write` allowances and the parity table. The live per-client checks moved to #741 (they need installed, logged-in clients and the owner).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | One write set and one network policy for all; a flag that fails nested is dropped, the cdamux sandbox stays |
| [[../../decisions/ADR-010-worker-cli-inheritance-and-tiers\|ADR-010]] | No CLI refused for lack of a native flag |
| [[../../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | Text guard remains default until #688; deny patterns only behind `--guard=sandbox` |

## Scope

### In scope

- Flag rendering per client (codex `--sandbox workspace-write`, Claude `sandbox.enabled`, Factory, Gemini) in `spawn.rs` / `worker.rs`, behind `--guard=sandbox`, as pure functions with unit tests (argv or settings JSON asserted). Flags are rendered but **not asserted to work nested**: that is #741.
- About 15 deny patterns for clients that take deny rules, behind `--guard=sandbox`.
- Worker prompts and `worker-settings.json`: allow `Write` to the report and commit-message paths inside the sandbox write set (the 13 `Write` denials of audit §2.1, `foam/research/system-audit-2026-12-18.md`).
- `cdamux/docs/client-parity.md`: a table per client (flag, rendered form, date, result) with every result cell set to **live check pending (#741)**.

### Out of scope

Live checks with real client binaries and logins (#741); default flip and guard deletion (#688); bwrap (#686); docs of ADR status (#689).

## Technical approach

- Rendered flags stay behind `--guard=sandbox`, which is off by default until #688, so a flag that later fails nested (#741) never affects a default run; #741 removes it from the wiring.
- Deny patterns live next to the other per-client rendering in `worker.rs`; reuse `worker_optin::customize_settings` rather than a new mechanism.
- Report and commit-message paths: derive from the worker's `$CDAMUX_HOME/runs/<id>` and `.orch/` dirs already in the write set; add only what is missing.
- Rebase on #686 before the PR (it merges first); resolve `worker.rs` and `client-parity.md` conflicts, never the reverse.

## Tasks

- [ ] Test (red) then render each flag; one unit test per client asserting the rendered form.
- [ ] Deny pattern set (about 15) and its test (a denied pattern is rendered; a read-only command is not matched).
- [ ] Report / commit-message `Write` allowance in prompts and `worker-settings.json`; test that the paths are inside the write set.
- [ ] `client-parity.md` table, results marked "live check pending (#741)".

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A rendered flag fails nested | Behind `--guard=sandbox` (not default); #741 verifies live in the final QA (PLAN-674) and unwires failures; #688 does not wait for it |
| Deny patterns reintroduce text-guard false positives | Patterns match effects (destructive git, secret paths), not command spelling; kept to about 15 |
| Conflicts with #686 | #686 merges first; this PR rebases |

## Test plan

- [ ] One unit test per rendered flag.
- [ ] Deny-pattern test; `Write` allowance paths inside the write set (macOS, no live client).

## Verification

- [ ] `bash scripts/verify.sh`

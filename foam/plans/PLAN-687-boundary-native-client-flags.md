# PLAN-687 — Native client sandbox flags stacked in the boundary

- **Status**: ready
- **PRD**: [[../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 3]]
- **Card**: [[../board/687-boundary-native-client-flags|687]] · **GitHub**: [#687](https://github.com/chatondearu/ai-dev-kit/issues/687)
- **Blocked by**: #685 (merged, PR #710)
- **Date**: 2026-12-19

## Summary

ADR-028 decision 2: a client's native sandbox runs inside the cdamux sandbox. #685 deliberately did not add native flags (Codex runs `--sandbox danger-full-access` because its own Seatbelt cannot nest). Each flag is UNVERIFIED in PLAN-674; verify live, keep only what works nested.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | One write set and one network policy for all; a flag that fails nested is dropped, the cdamux sandbox stays |
| [[../decisions/ADR-010-worker-cli-inheritance-and-tiers\|ADR-010]] | No CLI refused for lack of a native flag |
| [[../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | Text guard remains default until #688; deny patterns only behind `--guard=sandbox` |

## Scope

### In scope

- Live check per client (codex `--sandbox workspace-write`, Claude `sandbox.enabled`, Factory, Gemini), recorded in a table in `cdamux/docs/client-parity.md`: flag, date, result, one-line reason when rejected.
- Wire each kept flag in `spawn.rs` / `worker.rs` behind `--guard=sandbox`, with a spawn test; a rejected flag leaves the cdamux sandbox alone.
- About 15 deny patterns for clients that take deny rules, behind `--guard=sandbox`.
- Worker prompts and `worker-settings.json`: allow `Write` to the report and commit-message paths inside the sandbox write set (the 13 `Write` denials of audit §2.1, `foam/research/system-audit-2026-12-18.md`).

### Out of scope

Default flip and guard deletion (#688); bwrap (#686); docs of ADR status (#689).

## Technical approach

- Live checks need the real client binaries and their logins, which a worker may not have. Where a binary or login is missing, record "not checked" in the table and keep the flag out; do not guess. An `ask` to the owner is the path when a check needs a login.
- The probe is the #685 harness: a client run under `worker sandbox-run` with the flag, one write outside the worktree, one inside. Keep the result in `foam/research/` or the PR body, the table keeps the verdict.
- Deny patterns live next to the other per-client rendering in `worker.rs`; reuse `worker_optin::customize_settings` rather than a new mechanism.
- Report and commit-message paths: derive from the worker's `$CDAMUX_HOME/runs/<id>` and `.orch/` dirs already in the write set; add only what is missing.

## Tasks

- [ ] Inventory: which of the four clients are installed and logged in here; list the rest as "not checked".
- [ ] Live check per available client; fill the `client-parity.md` table.
- [ ] Test (red) then wire each kept flag; spawn test per flag.
- [ ] Deny pattern set (about 15) and its test (a denied pattern is rendered; a read-only command is not matched).
- [ ] Report / commit-message `Write` allowance in prompts and `worker-settings.json`; test that the paths are inside the write set.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A native sandbox fails nested and blocks all runs | Kept only after a live pass; default stays `--guard=text` in this slice |
| A client missing here, so no live result | "not checked" row, flag not wired; owner decides |
| Deny patterns reintroduce text-guard false positives | Patterns match effects (destructive git, secret paths), not command spelling; kept to about 15 |

## Test plan

- [ ] One spawn test per kept flag; one reason line per rejected flag.
- [ ] Write of a report and a commit-message file succeeds in a `--guard=sandbox` worker.

## Verification

- [ ] `bash scripts/verify.sh`

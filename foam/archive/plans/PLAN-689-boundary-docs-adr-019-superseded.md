# PLAN-689 — Effect-based boundary docs, ADR-019 superseded

- **Status**: done
- **PRD**: [[../../prd/PRD-cdamux-single-source-of-truth|PRD]]
- **Epic plan**: [[PLAN-674-effect-based-boundary|PLAN-674 § Slice 5]]
- **Card**: [[../../board/689-boundary-docs-adr-019-superseded|689]]
- **GitHub**: [#689](https://github.com/chatondearu/ai-dev-kit/issues/689)
- **Blocked by**: #688
- **Date**: 2026-12-19

## Summary

Docs-only slice: align docs, skills and ADR statuses with the boundary shipped in #685 to #688. No code change.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-028-effect-based-worker-boundary\|ADR-028]] | Status `accepted` |
| [[../../decisions/ADR-019-worker-permission-boundary\|ADR-019]] | Status `superseded by ADR-028`; its "no relay, tailnet token" rules noted as still true |
| ADR-010, ADR-017 | Add the amendment references ADR-028 already declares |

## Scope

### In scope

- ADR-028 `accepted`; ADR-019 front matter superseded by ADR-028, history text kept; ADR-010 and ADR-017 amendment notes.
- `cdamux/docs/client-parity.md` (the guard and `--unguarded` lines near 123-125, plus the native-flag table from #687), `doc/` pages, `cdamux/AGENTS.md` if it describes the guard.
- Worker prompts and skill text that mention the text guard or `--unguarded` (`skills/`, `cdamux/prompts/`).
- Close PLAN-674 and the board cards 685-689; confirm #667 and #615 closed, close them if not.

### Out of scope

Any code change; `--guard=text` removal after its release.

## Technical approach

- Start from `grep -rn "unguarded" doc cdamux/docs skills foam/decisions cdamux/prompts`; each hit is rewritten or, in ADR history text, left as is.
- Also grep "text guard", "ADR-019" and "guard" in skills to catch prose without the flag name.
- Run `cda-doc-hygiene` checks if present in `scripts/verify.sh`; fix broken wikilinks.

## Tasks

- [x] Grep inventory (kept in the PR body).
- [x] ADR-028, ADR-019, ADR-010, ADR-017 front matter and notes.
- [x] `client-parity.md`, `doc/`, prompts and skills rewrites.
- [x] Board cards 685-688 `done` (689 moves with this PR); PLAN-674 `done`; #667, #615 already closed.

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Docs describe the sandbox ahead of what #688 shipped | Written after #688 merged; each claim checked against the code or flag help |
| An ADR-019 rule lost by "superseded" | The still-true rules are quoted in ADR-028's status note |

## Test plan

- [x] `grep -rn "unguarded" doc cdamux/docs skills foam/decisions` hits only ADR history text, the "gone" notes, and `ORCH_UNGUARDED` (orch.sh still runs the text guard, ADR-028 follow-up).

## Verification

- [x] `bash scripts/verify.sh`

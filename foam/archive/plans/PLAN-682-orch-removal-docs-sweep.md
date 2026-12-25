# PLAN-682 — remove orch.sh, docs sweep, skill triage and foam diet

- **Status**: done
- **PRD**: [[../prd/PRD-682-orch-removal-docs-sweep|PRD-682]]
- **GitHub**: [#682](https://github.com/chatondearu/ai-dev-kit/issues/682) — slices #763–#770
- **Date**: 2026-12-19

## Summary

Phase D of the audit: delete the bash harness, rewrite the docs, triage skills, apply the foam diet. Design: audit §7 Phase D, §8, §4 skills and foam rows, roadmap slice 10.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] | Shims kept one release; deletion starts only after it (#767) |
| [[../../decisions/ADR-001-host-tools-vs-kit|ADR-001]] | Note added in #770: orchestration is cdamux |
| [[../../decisions/ADR-025-foam-holds-prd-and-plans|ADR-025]] | Amended in #770: card = contract, finished plans and PRDs under `foam/archive/` |
| [[../../decisions/ADR-016-foam-first-kanban|ADR-016]] / [[../../decisions/ADR-021-cdamux-live-board|ADR-021]] | Final wording in #764; allowlist unchanged, `foam/features/**` stays refused |
| [[../../decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | No `nix develop` wrapping in code or tests |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Harness and tests deletion (prompts and `tiers.tsv` kept, moved under `cdamux/` if needed), docs sweep with cosmetic renames, archive of unreferenced skills, `cda-orchestrator` split with a size check, the three foam-diet changes, ADR notes and a final repo check.

### Out of scope

- New orchestration behaviour, changes to the allowlist or board statuses, deleting any history.

## Technical approach

Mostly text and moves. Code touched: the Rust paths of `prompts/` and `tiers.tsv` if they move (#767), the allowlist refusal and Foam tab (#765), the archive step of `board reconcile` (#766), two checks in `scripts/verify.sh` (size of the orchestrator body, final repo check). Everything else is `git mv`, deletes and rewritten Markdown. Never run `install.sh` on the real config from tests or workers.

## Slices

One PR each. #759 and #761–#762 come from [[PLAN-681-orch-parity-shim|PLAN-681]], #731–#732 from [[PLAN-680-cdamux-merge-locks-queue|PLAN-680]].

| Slice | Issue | Blocked by | Tasks |
| ----- | ----- | ---------- | ----- |
| 1 | #763 | #761 | Archive the unreferenced skills; reference graph and candidate list in the PR |
| 2 | #764 | #732, #759, #761 | Foam diet: card = contract, PRD/plan for multi-PR work, card lint, ADR-016/021 final wording |
| 3 | #765 | #732 | Foam diet: drop `foam/features/` (archive, scaffold, Foam tab, `import-kanban`), allowlist keeps refusing it |
| 4 | #766 | #759, #764 | Foam diet: reconcile archives finished plans and PRDs; one-off run |
| 5 | #767 | #762 | Delete the bash harness and its tests (after one release with shims) |
| 6 | #768 | #767 | Docs sweep of `doc/` and `docs/`, cosmetic renames |
| 7 | #769 | #761, #763 | Split `cda-orchestrator` into an 8 KB body and `references/`, size check |
| 8 | #770 | #764–#769 | ADR-001 note, ADR-025 amended, final repo check in verify |

Order when unblocked: 1 ∥ 2 ∥ 3 (disjoint areas: skills, foam rules/skills text, foam/features and cdamux allowlist), then 4 and 7, then 5 (also waits for the release), then 6, then 8. Slices 2 and 3 both edit `cda-foam` skill text: the later PR rebases onto the earlier one. Slice 2 (#764) waits for #761: both edit the `cda-dev` and `cda-kanban` skill text.

## Tasks

- [x] Slice 1 (#763)
- [x] Slice 2 (#764)
- [x] Slice 3 (#765)
- [x] Slice 4 (#766)
- [x] Slice 5 (#767)
- [x] Slice 6 (#768)
- [x] Slice 7 (#769)
- [x] Slice 8 (#770)

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A deleted suite had unique coverage | Worker asks when a suite has no Rust or script equivalent; list of deleted suites with their replacement in the PR |
| Archiving a skill someone invokes by name | Evidence table in the PR; owner strikes names in review; archives stay under `archive/skills/` |
| Prompts or `tiers.tsv` read from the deleted tree | Resolve and move them in #767 with a path test |
| Plan archiving breaks links | Link rewrite plus a link check in verify; dry-run list reviewed before the one-off run |
| A stale branch re-adds `foam/features/` | The allowlist keeps refusing the path for one release |
| Docs drift again | Fenced commands are executed by a docs test (`--help` / `--dry-run`) |

## Test plan

- [ ] Slice 1: `install.sh` into a temp `HOME` links the kept set.
- [ ] Slice 2: card lint with and without a contract section.
- [ ] Slice 3: allowlist refusal, Foam tab, scaffold without features.
- [ ] Slice 4: three-plan fixture, idempotence, link rewrite.
- [x] Slice 5: prompts and `tiers.tsv` resolve (not moved: outside the deleted tree); `install.sh`, `doctor.sh` on a fresh checkout.
- [x] Slice 6: docs command check, relative links.
- [ ] Slice 7: size check fails on 9 KB, passes on the new body.
- [ ] Slice 8: final check script against a fixture tree of violations.

## Verification

- [ ] `bash scripts/verify.sh` on every slice
- [ ] Epics #681 and #682 `done` on the board after slice 8

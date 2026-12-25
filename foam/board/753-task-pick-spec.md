---
title: "feat(cdamux): cdamux task pick — fast-lane brief, card Acceptance and PLAN lookup resolved once as spec_ref"
status: done
priority: P2
updated: 2026-12-20
github_issue: 753
blocked_by: [677, 724]
---

## Goal

Spec resolution (PLAN > Agent Brief > card Acceptance or Done when) once, as `spec_ref` and lane, with a preflight. Slice 4 of epic #681 (row 17, risk L; Rust side of #664).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 4]] · brief: first comment of the issue

## Acceptance

- [ ] Precedence table test (plan, brief, card, combinations, none, untrusted commenter).
- [ ] A `## Done when` card and a linked plan of another number resolve; the preflight lists each missing piece.
- [ ] `cdamux run --issue N --dry-run` prints the `spec_ref`; `bash scripts/verify.sh` green.

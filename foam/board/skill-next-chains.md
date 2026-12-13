---
title: "feat(skills): add Next chaining hints across skill workflows"
status: in-review
priority: P2
updated: 2026-12-13
blocked_by: [design-router, skill-user-only]
---

## Goal

Skills on the agreed chains say what to invoke next.

Plan: [[../../plans/PLAN-skill-next-chains-hints|PLAN]] · PRD: [[../../prd/PRD-skill-routing|PRD]]

## Acceptance

- [x] Each chain step in the PRD names its successor; a `## Next` section (1–3 lines) is added where the skill did not already
- [x] A user-only target is written `Next: /<name>` for the human, not as a model invocation
- [x] `bash scripts/verify.sh` green

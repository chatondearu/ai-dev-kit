---
title: "feat(skills): add Next chaining hints across skill workflows"
status: in-progress
priority: P2
updated: 2026-12-12
blocked_by: [design-router, skill-user-only]
---

## Goal

Skills on the agreed chains say what to invoke next.

Plan: [[../../plans/PLAN-skill-next-chains-hints|PLAN]] · PRD: [[../../prd/PRD-skill-routing|PRD]]

## Acceptance

- [ ] Each chain step in the PRD ends with a `## Next` section (1–3 lines)
- [ ] A user-only target is written `Next: /<name>` for the human, not as a model invocation
- [ ] `bash scripts/verify.sh` green

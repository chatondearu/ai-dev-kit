---
title: "test(orch): live acceptance of the writer flow for both worker kinds"
status: ready
priority: P1
updated: 2026-12-23
blocked_by: [worker-flow-parity, orch-foam-card-brief, kit-single-source, verifier-waivers, git-fail-fast]
---

**Triage 2026-12-23 — blocked** by [[verifier-waivers]] and [[git-fail-fast]] (the other
three are done). The `orch.sh` ready-pickup worker below is now `cdamux run`; its agents
cannot run under the default sandbox yet ([[run-agents-sandbox-support]]).

## Goal

Prove live that the batch works. Run by the maintainer or the orchestrator, not by a worker.

Plan: [[../plans/PLAN-worker-flow-acceptance-run|PLAN]] · PRD: [[../prd/PRD-worker-flow-round-2|PRD]]

## Acceptance

- [ ] In a scratch repo, a fresh `cdamux worker spawn` worker **and** an `orch.sh`
      ready-pickup worker each branch, read code, commit, push, open a PR and move a foam
      card with `foam-board.sh`, with no denial (a denied read covered by the Read fallback
      is listed, not a failure)
- [ ] Every kept refusal of the plan is still refused
- [ ] Command table recorded in the plan

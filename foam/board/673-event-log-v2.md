---
title: "feat(cdamux): event log v2 + single append path; orch.sh writes to it"
status: done
priority: P1
updated: 2026-12-19
github_issue: 673
---

## Goal

One append-only event log is the source of truth; every writer appends through `cdamux log append`; `orch.sh` writes to it.

Plan: [[../archive/plans/PLAN-673-event-log-v2|PLAN-673]] · PRD: [[../prd/PRD-cdamux-single-source-of-truth|PRD]] · ADR-027

## Acceptance

- [ ] `cdamux log append` is the only journal writer; concurrent appenders give strictly increasing `seq`, no duplicate `idem`.
- [ ] Deleting `proj/` and the caches and running `cdamux proj` rebuilds them byte-compatible.
- [ ] An `orch.sh` run leaves `run.start` / `agent.spawn` / `msg` events.
- [ ] `cdamux events --v1` matches v1 fixtures; `bash scripts/verify.sh` green.

---
title: "feat(cdamux): launch a run agent through adapters — client per role, trust preflight, tmux runner"
status: done
priority: P2
updated: 2026-12-20
github_issue: 723
blocked_by: [721, 697]
---

## Goal

Launch one agent run for a role through the `AgentAdapter`: client precedence, trust preflight, settings, tmux runner. Slice 4 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 4]] · brief: the issue body

## Acceptance

- [ ] Translated `test_agents.sh` launch cases pass; stub agent runs in a throwaway tmux server.
- [ ] Launched command line equals the adapter's `worker spawn` output.
- [ ] `bash scripts/verify.sh` green; `lib/agents.sh` not modified.

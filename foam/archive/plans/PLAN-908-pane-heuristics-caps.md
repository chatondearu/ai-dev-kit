# PLAN-908 — pane heuristics only for clients with neither hooks nor a stream

- **Status**: draft
- **PRD**: [[../../prd/PRD-678-agent-adapter-acp|PRD-678]]
- **GitHub**: [#908](https://github.com/chatondearu/ai-dev-kit/issues/908) (blocks closing #678)
- **Date**: 2026-12-21

## Summary

Implement ADR-030 decision 5.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-030-agent-adapters|ADR-030]] | Decision 5: heuristics are the last resort |
| [[../../decisions/ADR-011-cdamux-unified-state-model|ADR-011]] | §3: Cursor still becomes `needs_input` from the pane |

## Technical approach

Add hooks / stream to `Caps` (`adapter/mod.rs`), set per adapter; `classify_session_ex` (`session.rs`) skips `pane_tail` when the session's client has either. Cursor has hooks but no needs-input event: model the capability as "reports needs_input", or amend ADR-030. Pick before coding. Unknown client keeps heuristics.

Decided (2026-12-21): no ADR amendment; `Caps` has `reports_needs_input` (claude, codex) and `stream` (acp).

- Factory is not classed as a stream: without a prompt file it runs as a TUI with no hooks.
- Hooks are opt-in and cdamux writes `status` itself, so claude / codex skip the pane text only once a hook wrote `turn`.
- Grok (permission notification not verified) and opencode (its plugin's `permission.asked` payload does not map to `needs_input`) keep the pane check.
- "Heuristics" here means reading the pane text; activity-based `working` / `idle` stays for every client.

## Tasks

- [x] Settle the Cursor case
- [x] `Caps` fields and gate

## Test plan

- [x] One case per class: hooks, stream, neither, Cursor, unknown.

## Verification

- [x] `bash scripts/verify.sh`

# PLAN-909 — `usage` events for claude, codex and factory workers

- **Status**: draft
- **PRD**: [[../../prd/PRD-678-agent-adapter-acp|PRD-678]]
- **GitHub**: [#909](https://github.com/chatondearu/ai-dev-kit/issues/909) (blocks closing #678)
- **Date**: 2026-12-21

## Summary

Only the ACP path records usage, so `cdamux cost` misses the other clients.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../../decisions/ADR-030-agent-adapters|ADR-030]] | One `usage` event per turn from each adapter that reports it |
| [[../../decisions/ADR-027-event-log-source-of-truth|ADR-027]] | Single append path, fail-open, idempotent |

## Technical approach

Print mode (`launch.rs`): request the stream format in `claude.rs` / `codex.rs` `print_cmd` and feed the output to `adapter/stream.rs::ingest`. Check what reads the raw log today (verdict files, watchdog, steer) before changing the format. Pane workers: hook capture, or a recorded limit.

## Tasks

- [x] Stream format and ingest in print mode (worker role only: other roles' logs are read as text)
- [x] Pane workers: documented limit (`doc/configuration.md`)

## Test plan

- [x] Fixture stream per client yields `usage` once, also when re-read (`adapter_stream.rs`, `adapter_gemini.rs`; launch wiring in `launch.rs` tests).

## Verification

- [ ] `bash scripts/verify.sh`

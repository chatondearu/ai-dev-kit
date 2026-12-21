---
title: "fix(cdamux): worker prompts must require Edit/Write and one plain command per call"
status: in-progress
priority: P2
updated: 2026-12-21
github_issue: 913
---

## Goal

Stop workers ending `blocked` because the ADR-019 guard denied a shell or python heredoc edit, or a chained command. Tell them which form to use; do not loosen the guard.

Evidence and examples: issue #913.

## Acceptance

- [ ] `cdamux/prompts/worker-preamble.md` and `skills/core/cda-dev/prompts/worker.md` say: edit with Edit/Write only (no heredoc, `sed -i` or redirect).
- [ ] Both say: tests and git commands run as separate plain commands, one per call.
- [ ] Both say: search guard-related names with Grep/Read, not a shell command holding the guarded word.
- [ ] `bash scripts/verify.sh` green.

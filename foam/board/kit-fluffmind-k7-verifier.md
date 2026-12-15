---
title: "feat(cda-dev): verifier and orchestrator read project memory through Fluffmind (K7)"
status: backlog
priority: P2
updated: 2026-12-16
blocked_by: [kit-fluffmind-2]
---

## Goal

When the repo root holds `.fluffmind.toml`, the foam-grounded verifier (`cda-graph`)
and the orchestrator read PRDs, plans, ADRs and cards through `cda-fluffmind`
(`fluffmind note read|query|search`), not from the checkout's mapped folder.

Brief: [fluffmind `agents-kit-brief`](https://github.com/chatondearu/fluffmind/blob/main/foam/board/agents-kit-brief.md)
(K7). Needs the worker allowlist of [[kit-fluffmind-2]] (K5) for workers to call
the CLI.

## Acceptance

- [ ] Verifier prompt / brief resolution reads memory through the CLI in a mapped
      repo; unchanged without the mapping file (test)
- [ ] Orchestrator brief lookup (`orch-foam-card-brief`) does the same (test)
- [ ] An exit 2 / 4 from the CLI stops the step and is relayed as an `ask`, never
      retried in a loop (test)
- [ ] `bash scripts/verify.sh` green

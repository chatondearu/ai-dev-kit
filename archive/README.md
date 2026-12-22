# Archived kit assets

Moved out of `skills/` so `install.sh` no longer links them into agents.

| Path | Archived | Reason |
| ---- | -------- | ------ |
| `task-management/` | 2026-10-03 | Overlapped foam `plans/` + Kanban; unused by the core orchestrator path |
| `foam-batch-orchestrator/` | 2026-10-07 | Deprecated alias of `cda-dev` (formerly `dev-orchestrator`); hard-cut rename |
| [`skills/`](skills/README.md) | 2026-12-22 | Four skills nothing in the kit references (#763) |

Restore by moving back under `skills/<category>/` and re-running `./install.sh`.

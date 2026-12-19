# Agent guide

Instructions for AI agents working in this repository.

<!-- agents-setup:managed -->

## Mandatory workflow

Every feature, fix, or decision that affects product, architecture, or design
must follow this sequence:

1. Follow the foam protocol (`cda-foam` § Protocol): read this file and
   `foam/index.md`, search ADRs/PRDs/plans and GitHub issues/PRs, confront the
   proposal with recorded decisions, cite sources.
2. Any feature or fix requested in chat — one subject or several — goes through
   `cda-dev` intake (`cda-dev/prompts/intake.md`): one round of questions, a
   breakdown, GO. A single child issue is fine. Do not start coding from chat,
   except a trivial fix (typo, one file and about 20 lines, no product decision):
   branch → commit → PR. Lane routing source:
   `cdamux/crates/cda-hook/src/kiss.rs` (`ROUTING` / `ORCH_ROUTING`).
3. For non-trivial scope, before coding a Kanban issue, `foam/prd/PRD-<n>-*.md` and
   `foam/plans/PLAN-<n>-*.md` exist (create the missing ones). A fast-lane Ready
   issue may use its triage agent brief instead (`cda-dev`, `cda-triage`).
4. After shipping or deciding: update foam (ADR, PRD status, feature lists) and
   refresh this file when stack or skills change.

Skills: **cda-foam**, **cda-prd**, **cda-plan**,
**cda-dev**, **cda-graph**, **cda-kanban**, **cda-doc-hygiene**,
**cda-agents**, **cda-commit**, **cda-review**.

## Project memory (foam)

| Path | Purpose |
| ---- | ------- |
| `foam/index.md` | Map of Content — start here |
| `foam/decisions/` | Architecture Decision Records |
| `foam/prd/` | Product requirements |
| `foam/plans/` | Implementation checklists |
| `foam/board/` | Kanban execution status (ADR-016) |

Sync feature lists: `cda-foam/scripts/import-kanban.sh`.

Cursor rule (if present): `.cursor/rules/product-memory.mdc`.

## Skills by context

| When | Skill |
| ---- | ----- |
| Bootstrap / update this file | `cda-agents` |
| ADRs, foam graph, import kanban | `cda-foam` |
| Project memory in a Fluffmind vault (`.fluffmind.toml` at the repo root) | `cda-fluffmind` |
| PRD from Kanban issue | `cda-prd` |
| Implementation plan from PRD | `cda-plan` |
| Feature / fix request in chat (one or many) → intake, PRs | `cda-dev` |
| Interactive cdamux orchestrator session | `cda-orchestrator` |
| Graph orchestration (parallel workers, graph-plan) | `cda-graph` |
| Issues, board, PRs, milestones | `cda-kanban` |
| Foam / PRD / plan layout verify | `cda-doc-hygiene` |
| Commits | `cda-commit` |
| Code review | `cda-review` |
| UI design: bold, anti-slop, brand DESIGN.md, a11y/UX audit | `cda-design` |
| Visual design pass (screenshot loop) | `cda-design-loop` |
| UX critique citing principles (Norman, Nielsen, HIG…) | `cda-design-principles` |
| User-facing `doc/` | `cda-docs` |
| Library docs | `cda-context7` |
| Open a URL in Zen | `cda-browser` |
| Nix / direnv projects | `nix-develop-shell`, `nix-direnv-setup` |

<!-- TYPE_OVERLAY -->

<!-- /agents-setup:managed -->

## Project-specific notes

_Add stack versions, deployment URLs, gotchas, and links below. Agents may update
this section when they learn durable facts about the repo._

Verify levels read by orch. Replace each command. Delete a line to fall back
to `verify:` for that role. `verify-gate` runs on the orchestrator only.

verify-slice: bash scripts/check.sh
verify-pr: bash scripts/verify.sh
verify-gate: bash scripts/ci-local.sh

Prefix a slice or pr command with `heavy` when it is a Nix build, lab up, or
Gradle test. `verify-gate` takes that host lock on its own.

# Architecture Decision Records

Status values: `proposed` | `accepted` | `deprecated` | `superseded`.

## Index

| ID | Title | Status | Tags |
| -- | ----- | ------ | ---- |
| [[ADR-001-host-tools-vs-kit|ADR-001]] | Host tools stay outside the kit | accepted (note 2026-12-24: orchestration is cdamux) | #architecture #tooling |
| [[ADR-002-orch-auto-and-fast-lane|ADR-002]] | Orch auto poller and fast-lane pickup | accepted ("one run at a time" amended by ADR-032; poller superseded in part by ADR-033) | #architecture #tooling #autonomy |
| [[ADR-003-cda-aitools|ADR-003]] | cda.aitools companion (experimental) | accepted | #architecture #tooling #deployment |
| [[ADR-004-cdamux|ADR-004]] | cdamux in-tree orchestrator | accepted | #architecture #tooling |
| [[ADR-005-cda-graph-orchestration|ADR-005]] | CDA graph orchestration | accepted | #architecture #tooling #autonomy |
| [[ADR-006-review-gate-fail-closed-verify|ADR-006]] | Independent review gate and fail-closed verify | accepted (amended by ADR-033) | #architecture #tooling #quality #autonomy |
| [[ADR-007-cdamux-session-hierarchy|ADR-007]] | cdamux session hierarchy: tmux links, tmux workers, sub-agent ledger | accepted | #architecture #tooling #autonomy |
| [[ADR-008-graphify-code-graph|ADR-008]] | Graphify code graph via cda.aitools | accepted | #architecture #tooling #deployment |
| [[ADR-009-cdamux-session-restore-registry|ADR-009]] | cdamux session restore registry | accepted | #architecture #tooling #resilience |
| [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]] | Worker CLI inheritance and tiers | accepted | #architecture #tooling #autonomy #cost |
| [[ADR-011-cdamux-unified-state-model|ADR-011]] | cdamux unified state model | accepted (§2, §4 superseded in part by ADR-027) | #architecture #tooling #autonomy #resilience |
| [[ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]] | Foam browser replaces Fleet Notes sidecar | superseded by ADR-034 | #architecture #cdamux #foam |
| [[ADR-013-mise-alongside-nix-devshell|ADR-013]] | Mise alongside Nix for daily Node/Rust toolchain (amended 2026-12-10: per-repo-kind policy, worktree trust) | accepted | #architecture #tooling |
| [[ADR-014-cdamux-dedicated-navigator-session|ADR-014]] | cdamux dedicated navigator session (replaces join-pane sidebar) | accepted | #architecture #tooling #cdamux |
| [[ADR-015-global-and-nested-orchestrators|ADR-015]] | Global and nested cdamux orchestrators | accepted | #architecture #tooling #cdamux #autonomy |
| [[ADR-016-foam-first-kanban|ADR-016]] | Foam-first kanban: the card is the contract, optional GH issues, meta auto-merge by `cdamux merge` | accepted (final wording 2026-12-22) | #architecture #tooling #autonomy #foam |
| [[ADR-017-worktree-build-cache-cleanup|ADR-017]] | Free build caches of finished worktrees; disk guard at spawn | accepted (amended 2026-12-31: temp folders, open-PR builds and clean published worktrees are removed) | #tooling #cdamux #disk |
| [[ADR-018-message-delivery-wake-line|ADR-018]] | Message delivery: wake line and hook hand-over, never a pasted body | accepted | #architecture #cdamux #security |
| [[ADR-019-worker-permission-boundary|ADR-019]] | Worker permission boundary: dontAsk + allowlist + push guard, no relay, tailnet token | superseded by ADR-028 (text guard and `--unguarded`; escalation and tailnet token rules stay) | #security #tooling #cdamux #autonomy |
| [[ADR-020-orch-run-liveness|ADR-020]] | orch run liveness: visible runs, no host-lab fix loop | superseded in part by ADR-031 (3, 5) and ADR-032 (4, queue amendment) | #architecture #tooling #autonomy #cdamux |
| [[ADR-021-cdamux-live-board|ADR-021]] | Live Board is a projection, not a second kanban (`proj board` folds the `tasks` log, ADR-029) | accepted (final wording 2026-12-22; Fleet Board tab removed by ADR-034) | #architecture #cdamux #foam |
| [[ADR-022-fleet-tui-two-tabs-agent-availability|ADR-022]] | Fleet TUI: two top tabs, agent availability in `[agents.<id>]` | accepted (side tabs amended by ADR-034) | #architecture #cdamux #ux |
| [[ADR-023-owner-presence-aware-delivery|ADR-023]] | Owner-presence-aware delivery and digest-first wakes | accepted | #architecture #cdamux #cost |
| [[ADR-024-failure-class-and-tiers|ADR-024]] | Failure class decides the next tier; the parent chooses | accepted (§6 channel superseded by ADR-031; §2, §3 kept) | #architecture #tooling #autonomy #cost |
| [[ADR-025-foam-holds-prd-and-plans|ADR-025]] | foam is the project memory: PRDs and plans under `foam/` | accepted (amended 2026-12-24: card = contract, `foam/archive/`, no `foam/features/`) | #architecture #tooling #foam |
| [[ADR-026-heavy-verify-lock|ADR-026]] | Host-wide lock for heavy verify steps | accepted (kept by ADR-031) | #architecture #tooling |
| [[ADR-027-event-log-source-of-truth|ADR-027]] | The event log is the source of truth (supersedes ADR-011 §2, §4) | accepted (2026-12-31: the v1 log ends when its outside readers are on v2) | #architecture #cdamux #resilience |
| [[ADR-028-effect-based-worker-boundary|ADR-028]] | Effect-based, client-agnostic worker boundary (supersedes ADR-019) | accepted (amended 2026-12-31: text guard frozen until removal; a detected secret blocks) | #security #cdamux #autonomy |
| [[ADR-029-task-graph|ADR-029]] | The task graph lives in the event log (supersedes ADR-005 §2, §4) | accepted | #architecture #cdamux #autonomy |
| [[ADR-030-agent-adapters|ADR-030]] | Agent adapters: one trait per client, ACP first (amends ADR-010 §2.4 and §7) | accepted | #architecture #cdamux #autonomy #cost |
| [[ADR-031-cdamux-run|ADR-031]] | `cdamux run`: the worker loop moves to Rust (supersedes ADR-020 in part and ADR-024 §6 channel) | accepted | #architecture #cdamux #autonomy |
| [[ADR-032-cdamux-merge-locks-queue|ADR-032]] | `cdamux merge`, run lock and job queue (supersedes ADR-020 queue in part, amends ADR-002 run lock; accepts ADR-016) | accepted | #architecture #cdamux #autonomy #security |
| [[ADR-033-cdamux-run-parity-shim|ADR-033]] | `cdamux run` parity: review task kind, frontier, `--watch`, bash shims (amends ADR-006, supersedes the ADR-002 poller in part) | accepted | #architecture #cdamux #autonomy |
| [[ADR-034-fleet-side-tabs-preview-and-graph|ADR-034]] | Fleet side tabs: Preview and Orch graph only (supersedes ADR-012, amends ADR-021 and ADR-022) | accepted | #architecture #cdamux #ux |
| [[ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035]] | The kit is decoupled from cdamux, and any interface can drive cdamux (no T3 Code fork) | accepted | #architecture #cdamux #tooling #ux |

## Template

Copy [[ADR-template|ADR-template]] → `ADR-NNN-short-slug.md`, number sequentially.

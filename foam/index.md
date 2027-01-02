# Project memory

Map of Content (MOC). Start here before product or architecture decisions.

## How to use

1. **Single-PR work** → a [[board/README|foam/board/]] card with `## Goal` and `## Acceptance` (or
   `## Done when`) is the contract (ADR-016). Optional GH issue on a card; Projects is not SoT.
2. **Multi-PR work or an architecture decision** → `cda-prd` → `foam/prd/PRD-NNN-slug.md`,
   then `cda-plan` → `foam/plans/PLAN-NNN-slug.md`, link ADRs.
3. **Technical choice** → `foam/decisions/ADR-NNN-slug.md`.

**Where files live:** [[product/documentation-layout|Documentation layout]] (do not add
`docs/superpowers/` or PRDs/plans outside `foam/prd/` / `foam/plans/`,
[[decisions/ADR-025-foam-holds-prd-and-plans|ADR-025]]).

## Product

- [[product/vision|Vision & positioning]]
- [[product/documentation-layout|Documentation layout (canonical paths)]]

## Features

- [[out-of-scope|Features ruled out]]
- [[archive/features/index|Old feature catalog (archived)]]

## Architecture

- Operator docs (orch / headless / AFK): repo [`doc/`](../doc/README.md)
- [[architecture/live-board|Live Board projection]]
- [[research/tier-usage-baseline|Tier usage baseline]] (#974; measured table pending)
- [[research/factory-measures-baseline|Factory measures baseline]] (factory slice 0.3; host table pending)
- [[research/factory-landing-trial-2027-01|Factory landing trial]] (factory slice 0.5: fast-forward recommended; accepted under the protection of `main`)
- [[research/factory-disk-inventory-2027-01|Factory disk inventory]] (factory slice 0.6: size by kind, worktrees, cold and warm builds)
- [[research/orchestration-v2|Orchestration v2 study]] (board vs messages, pull vs push, context budget; decision card [[board/orch-v2-decision|orch-v2-decision]])
- [Factory review 2026-12-30](research/factory-review-2026-12-30.html) (HTML, French: flows, figures, ranked recommendations; study only, nothing decided). Plan, phases 0 and 1 approved 2026-12-31: [PLAN-factory-throughput](plans/PLAN-factory-throughput.md) ([review page](plans/PLAN-factory-throughput.html), French)

## Current direction (2027-01-02)

Resuming orchestration: [[research/handoff-2027-01-02|Handoff 2027-01-02]].

[[decisions/ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035]]: the kit is decoupled from cdamux, cdamux's contract is opened, the interface is a replaceable client.

- [[prd/PRD-kit-cdamux-decoupling|PRD]] · [[plans/PLAN-kit-cdamux-decoupling|plan]]
- This week: [[board/decouple-0-view-experiment|3-day experiment]] · [[board/decouple-1-neutral-parent-protocol|neutral parent protocol]] · [[board/decouple-2-cdamux-skills|orchestrator skill under cdamux]]
- Open questions: [several subscriptions](research/multi-account-2027-01.md) ([[board/decouple-q-multi-account|card]]) · [server cdamux](research/cdamux-server-2027-01.md) ([[board/decouple-q-server|card]])
- [T3 Code or cdamux](research/t3code-vs-cdamux-2027-01.html) (HTML, French: the study behind ADR-035)

## Decisions (ADRs)

Index: [[decisions/index|All ADRs]]

- [[decisions/ADR-001-host-tools-vs-kit|ADR-001 — Host tools stay outside the kit]] (orchestration is cdamux)
- [[decisions/ADR-002-orch-auto-and-fast-lane|ADR-002 — Orch auto poller and fast-lane]] (poller superseded in part by ADR-033)
- [[decisions/ADR-003-cda-aitools|ADR-003 — cda.aitools companion (experimental)]]
- [[decisions/ADR-004-cdamux|ADR-004 — cdamux in-tree orchestrator]]
- [[decisions/ADR-005-cda-graph-orchestration|ADR-005 — CDA graph orchestration]]
- [[decisions/ADR-006-review-gate-fail-closed-verify|ADR-006 — Independent review gate and fail-closed verify]] (amended by ADR-033)
- [[decisions/ADR-007-cdamux-session-hierarchy|ADR-007 — cdamux session hierarchy]]
- [[decisions/ADR-008-graphify-code-graph|ADR-008 — Graphify code graph via cda.aitools]]
- [[decisions/ADR-009-cdamux-session-restore-registry|ADR-009 — cdamux session restore registry]]
- [[decisions/ADR-010-worker-cli-inheritance-and-tiers|ADR-010 — Worker CLI inheritance and tiers]]
- [[decisions/ADR-011-cdamux-unified-state-model|ADR-011 — cdamux unified state model]]
- [[decisions/ADR-012-foam-browser-replaces-notes-sidecar|ADR-012 — Foam browser replaces Notes sidecar]] (superseded by ADR-034)
- [[decisions/ADR-013-mise-alongside-nix-devshell|ADR-013 — Mise alongside Nix for daily Node/Rust]]
- [[decisions/ADR-014-cdamux-dedicated-navigator-session|ADR-014 — cdamux dedicated navigator session]]
- [[decisions/ADR-015-global-and-nested-orchestrators|ADR-015 — Global and nested cdamux orchestrators]]
- [[decisions/ADR-016-foam-first-kanban|ADR-016 — Foam-first kanban]]
- [[decisions/ADR-017-worktree-build-cache-cleanup|ADR-017 — Worktree build-cache cleanup and spawn disk guard]] (amended 2026-12-31: more automatic removal)
- [[decisions/ADR-018-message-delivery-wake-line|ADR-018 — Message delivery: wake line, never a pasted body]]
- [[decisions/ADR-019-worker-permission-boundary|ADR-019 — Worker permission boundary]] (superseded in part by ADR-028)
- [[decisions/ADR-020-orch-run-liveness|ADR-020 — orch run liveness]]
- [[decisions/ADR-021-cdamux-live-board|ADR-021 — Live Board is a projection]] (Fleet tab removed by ADR-034)
- [[decisions/ADR-024-failure-class-and-tiers|ADR-024 — Failure class and four tiers]]
- [[decisions/ADR-025-foam-holds-prd-and-plans|ADR-025 — foam is the project memory]] (amended: card = contract, finished plans and PRDs in `foam/archive/`)
- [[decisions/ADR-026-heavy-verify-lock|ADR-026 — Host-wide lock for heavy verify steps]]
- [[decisions/ADR-027-event-log-source-of-truth|ADR-027 — The event log is the source of truth]] (accepted 2026-12-31)
- [[decisions/ADR-028-effect-based-worker-boundary|ADR-028 — Effect-based worker boundary]] (supersedes ADR-019; amended 2026-12-31: text guard, secrets)
- [[decisions/ADR-029-task-graph|ADR-029 — The task graph lives in the event log]] (supersedes ADR-005 §2, §4)
- [[decisions/ADR-030-agent-adapters|ADR-030 — Agent adapters: one trait per client, ACP first]]
- [[decisions/ADR-031-cdamux-run|ADR-031 — `cdamux run`: the worker loop in Rust]]
- [[decisions/ADR-032-cdamux-merge-locks-queue|ADR-032 — `cdamux merge`, run lock and job queue]] (amended 2026-12-31: secret check)
- [[decisions/ADR-033-cdamux-run-parity-shim|ADR-033 — `cdamux run` parity and the bash shims]]
- [[decisions/ADR-034-fleet-side-tabs-preview-and-graph|ADR-034 — Fleet side tabs: Preview and Orch graph only]] (also covers ADR-022's side tabs)
- [[decisions/ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035 — Kit decoupled from cdamux; open contract, replaceable interface]]
- [[board/README|Foam board]] (execution status; ADR-016)
- [[graph/README|Foam machine graph + orch overlay]]
- [[handoff/2026-12-21-kit-plan|Handoff 2026-12-21]] (ai-dev-kit improvement plan paused: status, critical path, resume)

## PRDs & plans

| PRD | Status |
| --- | ------ |
| [[prd/PRD-kit-cdamux-decoupling|PRD kit / cdamux decoupling]] kit without cdamux, any interface (plan: [[plans/PLAN-kit-cdamux-decoupling|PLAN]]; [[decisions/ADR-035-kit-decoupled-cdamux-contract-replaceable-ui|ADR-035]]) | approved |
| [[archive/prd/PRD-1005-cdamux-tui-redesign|PRD-1005]] cdamux TUI redesign: external open, Fleet badges, orchestration graph (plan: [[archive/plans/PLAN-1005-cdamux-tui-redesign|PLAN-1005]]; slices #1006–#1013; 0.1.0 is out, #1006 first) | approved |
| [[archive/prd/PRD-682-orch-removal-docs-sweep|PRD-682]] remove orch.sh, docs sweep, skill triage, foam diet (plan: [[archive/plans/PLAN-682-orch-removal-docs-sweep|PLAN-682]]; slices #763–#770) | shipped |
| [[archive/prd/PRD-681-orch-parity-shim|PRD-681]] orch.sh parity (review, frontier, pr-fix, watch) and shims; [[decisions/ADR-033-cdamux-run-parity-shim|ADR-033]] (plan: [[archive/plans/PLAN-681-orch-parity-shim|PLAN-681]]; slices #750–#762) | shipped |
| [[prd/PRD-worker-flow-round-2|PRD worker flow round 2]] `orch.sh` parity, one kit source, verifier waivers, git fail-fast (plans: [[plans/PLAN-worker-flow-parity-permissions|parity]], [[plans/PLAN-orch-foam-card-brief-resolve|card brief]], [[plans/PLAN-kit-single-source-nix-hooks|single source]], [[plans/PLAN-verifier-waivers-skip-design|waivers]], [[plans/PLAN-git-fail-fast-network|git]], [[plans/PLAN-worker-flow-acceptance-run|acceptance]]) | approved |
| [[prd/PRD-533-node-free-kit-hooks|PRD-533]] node-free kit hooks: `cda-hook` replaces every JS hook and guard (plans: [[plans/PLAN-534-cda-hook-worker-guards|PLAN-534]], [[plans/PLAN-535-cda-hook-cdamux-hooks|PLAN-535]], [[plans/PLAN-536-cda-hook-kiss-hooks|PLAN-536]]) | approved |
| [[prd/PRD-worker-readonly-allowlist|PRD worker read-only allowlist]] workers run read-only commands unattended (plan: [[plans/PLAN-worker-readonly-allowlist|PLAN]]; blocked by 534) | approved |
| [[archive/prd/PRD-530-toolchain-policy-and-worktree-trust|PRD-530]] toolchain policy (ADR-013 amendment) + worktree trust + restore of never-started sessions (plan: [[archive/plans/PLAN-531-worktree-trust-preflight|PLAN-531]]; #530, #532 fast lane) | approved |
| [[prd/PRD-worker-writer-flow-unattended|PRD worker writer flow]] workers run the writer flow unattended (plans: [[plans/PLAN-worker-writer-flow-permissions|permissions]], [[plans/PLAN-worker-wip-handoff-cdamux|wip handoff]], [[plans/PLAN-orch-wip-rules-skill|orchestrator skill]]) | approved |
| [[prd/PRD-513-cdamux-agent-accounts|PRD-513-cdamux-agent-accounts]] | approved |
| [[archive/prd/PRD-482-cdamux-live-board|PRD-482]] live Board projection (plan: [[archive/plans/PLAN-482-cdamux-live-board|PLAN-482]]) | approved |
| [[prd/PRD-459-orch-run-liveness|PRD-459]] orch run liveness: replaceable push guard, lab verify blocks, silent graph-fix watchdog, lock retry after release, parent heartbeat (plans: [[archive/plans/PLAN-460-guard-mode-0444|PLAN-460]], [[archive/plans/PLAN-461-lab-verify-blocked|PLAN-461]], [[archive/plans/PLAN-462-lock-retry-after-release|PLAN-462]], [[archive/plans/PLAN-463-silent-graph-fix-watchdog|PLAN-463]], [[archive/plans/PLAN-464-orch-parent-heartbeat|PLAN-464]], [[archive/plans/PLAN-471-merge-lock-board-reconcile|PLAN-471]]) | approved |
| [[archive/prd/PRD-403-foam-first-kanban|PRD-403]] foam-first kanban, worker meta auto-merge, global resume index (plans: [[archive/plans/PLAN-404-adr-016-foam-first-kanban|PLAN-404]], [[archive/plans/PLAN-405-skills-foam-board|PLAN-405]], [[archive/plans/PLAN-406-worker-meta-automerge|PLAN-406]], [[archive/plans/PLAN-407-cdamux-board-index|PLAN-407]], [[archive/plans/PLAN-408-foam-board-rollout|PLAN-408]]) | approved |
| [[prd/PRD-357-global-orchestrator|PRD-357]] global orchestrator across cdamux projects (plans: [[plans/PLAN-363-worker-spawn-repo|PLAN-363]], [[plans/PLAN-364-orch-new-global|PLAN-364]], [[plans/PLAN-366-global-worker-cap|PLAN-366]], [[plans/PLAN-367-orchestrator-global-section|PLAN-367]], [[plans/PLAN-365-nested-project-orchestrator|PLAN-365]]) | shipped |
| [[prd/PRD-356-orchestrator-actually-orchestrates|PRD-356]] orchestrator sessions actually orchestrate (plans: [[plans/PLAN-358-cdamux-orch-boot-prompt-file|PLAN-358]], [[plans/PLAN-359-role-aware-routing|PLAN-359]], [[plans/PLAN-360-orchestrator-hard-rules|PLAN-360]], [[plans/PLAN-361-isolate-tests-cdamux-home|PLAN-361]], [[plans/PLAN-362-merge-no-harness-fallbacks|PLAN-362]]) | shipped |
| [[prd/PRD-353-harden-orch-export-without-compgen|PRD-353]] harden orch export without compgen (plan: [[plans/PLAN-354-fix-cda-dev-harden-orch-export-functions-for-shells-without-|PLAN-354]]) | approved |
| [[prd/PRD-348-cdamux-opt-in-nav-bind-and-docs|PRD-348]] opt-in nav bind + docs (plans: [[plans/PLAN-349-feat-aitools-install-opt-in-cdamux-nav-bind|PLAN-349]], [[archive/plans/PLAN-350-docs-cdamux-kit-nav-dismiss-hygiene|PLAN-350]]) | approved |
| [[prd/PRD-343-coolify-cli-in-kit|PRD-343]] Coolify CLI in kit (plans: [[plans/PLAN-344-feat-aitools-package-coolify-cli-opt-in-cda-aitools-coolify|PLAN-344]], [[plans/PLAN-345-docs-coolify-point-coolify-ops-at-cli-note-cli-first-prefere|PLAN-345]]) | approved |
| [[prd/PRD-334-cdamux-fleet-hygiene-navigator|PRD-334]] Fleet hygiene + dedicated navigator (plans: [[plans/PLAN-335-fix-cdamux-residual-reattach-after-session-kill|PLAN-335]], [[plans/PLAN-336-feat-cdamux-fleet-ui-dismiss-under-session-rows|PLAN-336]], [[plans/PLAN-337-feat-cdamux-dedicated-navigator-session|PLAN-337]]) | shipped |
| [[prd/PRD-329-cdamux-sidebar-hover-click-activate|PRD-329]] sidebar hover/click (plan: [[plans/PLAN-331-feat-cdamux-sidebar-hover-and-click-to-activate|PLAN-331]]) | approved |
| [[prd/PRD-315-cdamux-orchestration-cockpit|PRD-315-cdamux-orchestration-cockpit]] | approved |
| [[prd/PRD-307-finalize-stale-session-kill|PRD-307-finalize-stale-session-kill]] | approved |
| [[prd/PRD-293-cdamux-fast-popup-open|PRD-293]] fast Alt-P / dashboard open (plans: [[plans/PLAN-294-perf-cdamux-lazy-load-foam-sidecar-until-foam-tab-selected|PLAN-294]], [[plans/PLAN-295-perf-cdamux-bound-run-agent-listing-on-dashboard-open|PLAN-295]], [[plans/PLAN-296-chore-cdamux-first-paint-timing-hook-dogfood-alt-p-checklist|PLAN-296]], [[plans/PLAN-297-feat-cdamux-optional-fast-alt-p-bind-via-cdamux-pick|PLAN-297]]) | approved |
| [[prd/PRD-290-mise-alongside-nix|PRD-290]] Mise alongside Nix (plan: [[plans/PLAN-290-feat-kit-add-mise-toml-and-optional-mise-run-verify-adr-013|PLAN-290]]) | approved |
| [[prd/PRD-239-orchestrator-session|PRD-239]] orchestrator session (unified state; slice 4 last: [[plans/PLAN-257-cdamux-fleet-orch-ui|PLAN-257]], [[plans/PLAN-258-cdamux-orch-restore|PLAN-258]], [[plans/PLAN-259-cdamux-state-gc|PLAN-259]]) | shipped |
| [[prd/PRD-33-cda-aitools|PRD-33]] cda.aitools companion | shipped |
| [[prd/PRD-25-kiss-audit-orch-gh-board|PRD-25]] kiss-audit orch+gh-board | shipped |
| [[prd/PRD-6-kiss-audit-fixes|PRD-6]] prior kiss-audit batch | shipped |
| [[prd/PRD-72-cdamux-worktree-session-chrome|PRD-72]] cdamux worktree session chrome | approved |
| [[prd/PRD-75-cdamux-keymap-settings-form|PRD-75]] cdamux keymap + Settings form | shipped |
| [[prd/PRD-79-cdamux-widgets-extract|PRD-79]] cdamux widgets extract | approved |
| [[prd/PRD-83-cdamux-fleet-status-preview-agent|PRD-83]] cdamux Fleet status/preview/agent tag | approved |
| [[prd/PRD-90-kiss-audit-2026-11|PRD-90]] kiss-audit 2026-11 fixes (plan: [[archive/plans/PLAN-90-kiss-audit-2026-11|PLAN-90]]) | shipped |
| [[prd/PRD-129-kiss-audit-2026-11-03|PRD-129]] kiss-audit 2026-11-03 fixes (plan: [[archive/plans/PLAN-129-kiss-audit-2026-11-03|PLAN-129]]) | shipped |
| [[prd/PRD-155-cdamux-agent-map-ux|PRD-155]] cdamux agent map UX (plan: [[archive/plans/PLAN-155-cdamux-agent-map-ux|PLAN-155]]) | shipped |
| [[archive/prd/PRD-195-cdamux-session-resume|PRD-195]] cdamux session resume (plan: [[archive/plans/PLAN-195-cdamux-session-resume|PLAN-195]]) | approved |
| [[prd/PRD-265-cdamux-foam-browser|PRD-265]] cdamux Foam browser replaces Notes (plans: [[plans/PLAN-266-docs-foam-record-adr-foam-browser-replaces-notes-sidecar|PLAN-266]], [[plans/PLAN-267-feat-cdamux-resolve-foam-and-replace-notes-tab-with-foam-bro|PLAN-267]], [[plans/PLAN-268-feat-cdamux-render-selected-foam-markdown-in-sidecar|PLAN-268]], [[plans/PLAN-269-feat-cdamux-deep-link-foam-paths-into-foam-tab|PLAN-269]]) | approved |

- PRD template: `foam/prd/template.md`
- Plan template: `foam/plans/template.md`

## Tags

`#product` `#architecture` `#deployment` `#data` `#auth`

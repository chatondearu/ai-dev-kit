# ADR-002 — Orch auto poller and fast-lane pickup

- **Status**: accepted; the `orch-auto` poller and its systemd template (decisions 2-3) superseded in
  part by [[ADR-033-cdamux-run-parity-shim|ADR-033]]
- **Date**: 2026-10-18
- **Tags**: #architecture #tooling #autonomy

## Context

We want AFK autonomy: clear GitHub tickets become CI-green PRs without a human
sitting in the IDE. [ADR-001](ADR-001-host-tools-vs-kit.md) already splits
**headless** (one prompt + verify, no Kanban/PR) from **orch** (Kanban,
worktrees, PRs). Extending headless with `--issue` / PR open would blur that
boundary for no gain — `ready-pickup` already does ticket → PR.

Two gaps remain:

1. **Heavy artifacts** — `ready-pickup` docs assumed PRD + `plans/PLAN-*` even
   when triage already wrote a durable agent brief (bugs / bounded scope).
2. **Manual dispatch** — someone must run `orch.sh --mode ready-pickup`; there
   is no opt-in poller that can be started/stopped so a laptop stays free.

## Decision

1. **Fast-lane** — If Status Ready and no `plans/PLAN-<id>-*` exists, the
   contract is the triage **agent brief** (`LANE=fast`). If a plan exists,
   `LANE=full` (plan + optional PRD) as today. No brief and no plan → block.
2. **Auto poller** — `skills/core/cda-dev/scripts/orch-auto.sh` discovers Ready
   issues (skip `triage:ready-for-human`, skip open PR on the expected branch),
   then calls `orch.sh --mode ready-pickup`. One run at a time (`flock`)
   (*amended by ADR-032*: same semantics, held by the Rust lock module).
3. **Service opt-in** — Ship **templates** for systemd user `service` + `timer`
   (not enabled by `install.sh`). Operator toggles with
   `systemctl --user start|stop cda-orch-auto.timer`. Prefer a dedicated host
   (clone + `gh` + agent CLI) when the laptop should stay free.
4. **Headless unchanged** — still no issue/PR/worktree path (ADR-001).

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Teach `headless.sh` `--issue` + open PR | Contradicts ADR-001; duplicates orch |
| Always require PRD/plan | Blocks clear bugs that already have an agent brief |
| Always-on kit daemon from `install.sh` | Occupies host by default; fights ADR-001 host boundary |
| GitHub Actions as the only runner | Agent CLIs + secrets are awkward on GHA; local/dedicated host is simpler |

## Consequences

- **Positive**: Clear tickets can AFK to a mergeable PR; operator controls load
  via systemd start/stop; headless stays a light local tool.
- **Negative**: Fast-lane quality depends on triage brief discipline; mis-triaged
  cards can still be picked up.
- **Constraint**: Units stay templates unless the operator copies and enables
  them. Auto-merge of **product / `doc/` / skills** diffs stays forbidden.
- **Amended by [[ADR-010-worker-cli-inheritance-and-tiers|ADR-010]]**: `orch-auto.sh`
  exits 2 when `ORCH_AGENT` is empty (an AFK timer has no parent session to inherit
  a CLI from); set it in the env file.
- **Amended by [[ADR-016-foam-first-kanban|ADR-016]]** (proposed): Ready listing
  comes from `foam/board/`, not GitHub Projects. Workers may `gh pr merge`
  their own PR when the diff is only the meta allowlist (`foam/board/**`,
  `prd/`, `plans/`, `foam/decisions/`, other non-status foam). Fast-lane vs
  full-lane and the poller itself are unchanged.
- **Amended 2026-12-11 (decision 1, second brief source)**: the fast-lane contract is
  the triage agent brief **or** the foam card. Order: trusted `## Agent Brief` comment
  first (numeric ids only), then the card when its status is `ready` and it has a
  `## Acceptance` section. A slug id never calls `gh`. Trust rule (fail closed,
  [[ADR-006-review-gate-fail-closed-verify|ADR-006]]): the card is read from the worker
  worktree cut at `ORCH_BASE` (`origin/<default>`) before the worker runs, so only merged
  text becomes the contract. No brief, no plan and no such card → block. See
  [[../plans/PLAN-orch-foam-card-brief-resolve|PLAN orch-foam-card-brief-resolve]].

- **Superseded in part by [[ADR-033-cdamux-run-parity-shim|ADR-033]]** (2026-12-22, #762): the
  poller is one tick of `cdamux run --watch` (decision 7), run by the global orchestrator or a timer;
  `orch-auto.sh` is a shim over `run --watch --once` for one release. The fast lane (decision 1) and
  headless (decision 4) stand.

## References

- Operator docs: [`doc/orchestration.md`](../../doc/orchestration.md),
  [`doc/architecture.md`](../../doc/architecture.md)
- `skills/core/cda-dev/scripts/orch.sh`, `orch-auto.sh`
- `skills/core/cda-dev/templates/systemd/`
- `skills/core/cda-triage/` (agent brief → Ready)
- [[ADR-001-host-tools-vs-kit|ADR-001]]
- [[ADR-016-foam-first-kanban|ADR-016]] (Ready listing + meta auto-merge)

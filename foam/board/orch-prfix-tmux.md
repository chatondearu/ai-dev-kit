---
title: "fix(orch): pr-fix workers run in tmux and register with cdamux"
status: backlog
priority: P2
updated: 2026-12-23
---

**Triage 2026-12-23 — obsolete, replaced by `cdamux run --mode pr-fix`.** The launcher
described below is gone. The gap remains in part: `run_pr_fix_host.rs` runs `bash -c
<agent>`, with no tmux and no record. #959 routes it through `launch::launch` (tmux); it
does not ask for a `digest` / `peek` entry.

## Goal

An `orch.sh --mode pr-fix` run can be watched and attached to like a
ready-pickup run: its agents run in tmux and its worker shows in cdamux.

Plan: [[../plans/PLAN-orch-prfix-tmux-worker-id|PLAN]]

## Problem

Seen on 2026-12-11 with `orch.sh --mode pr-fix --pr 563`, `ORCH_TMUX` unset
(default 1): the agent ran headless (`claude -p`), no tmux session existed, and
`cdamux digest` showed `workers: none`.

`orch_agent_run` (`lib/agents.sh`) uses tmux only when `ORCH_WORKER_ID` is set,
and the same variable gates the cdamux worker record. Ready-pickup sets it; the
pr-fix branch of `orch.sh` never does. So the pr-fix worker, its grounding
verifier, its reviewer and its review fix iteration all run headless.

This contradicts [[../decisions/ADR-011-cdamux-unified-state-model|ADR-011]] §1
(`orch.sh` workers run in tmux by default).

## Acceptance

- [ ] During a pr-fix run, `cdamux digest` lists worker `pr-<N>` and
      `cdamux worker peek pr-<N>` shows its pane
- [ ] A tmux session `orch-<run>-pr-<N>` exists while an agent of the run works
      (worker, verifier, reviewer)
- [ ] When the run ends, the worker record is `done`, `blocked` or `error`,
      never `working`
- [ ] `ORCH_TMUX=0` and `--sandbox` still run headless
- [ ] A shell test covers the launcher choice for pr-fix

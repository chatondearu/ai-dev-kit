---
title: "fix(orch): workers finish the writer flow (gh, foam-board, rm, body-file, read fallback)"
status: done
priority: P0
updated: 2026-12-11
blocked_by: [534, worker-wip-handoff]
---

## Goal

A cdamux worker and an `orch.sh` worker run the allowed `gh` commands and `foam-board.sh`
from an installed kit, remove their own untracked files, and do not end a run on a denied
read, without weakening ADR-019.

Plan: [[../../plans/PLAN-worker-flow-parity-permissions|PLAN]] · PRD: [[../../prd/PRD-worker-flow-round-2|PRD]]

## Dependency

After PR #542 (Rust guard) and PR #546 (same `worker.rs` / `main.rs`).

## Acceptance

- [ ] `foam-board.sh claim|set-status` runs by the resolved kit path and through the
      `~/.claude/skills` link; an id with a slash is refused
- [ ] `gh issue comment`, `gh run view --log`, `gh auth status` run; `gh issue create` runs
      only with `cdamux worker spawn --planner`
- [ ] `rm` of an untracked file of the worktree runs; tracked, outside or recursive is refused
- [ ] `--body-file` under `/tmp` or `$CDAMUX_HOME` runs; secret subdirectories are refused
- [ ] `checkout -B` / `cherry-pick` of another branch and a push to it stay refused
- [ ] Worker prompts: read fallback; the open-PR step names `--body-file`
- [ ] One guard test per new allow and per kept refusal; ADR-019 amendment;
      `bash scripts/verify.sh` green

## Still denied (2026-12-14)

`foam-board.sh set-status <id> review` and `gh run view` / `gh run list --log`
were denied on a later run. `review` is not a status (`in-review` is).
Follow-up: [[orch-prfix-and-guard-gaps]] item 5. This card stays done.

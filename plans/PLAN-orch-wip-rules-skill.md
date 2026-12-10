# PLAN — cda-orchestrator: maintainer one-liners, WIP handoff, kill --force, msg escalated

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-writer-flow-unattended|PRD worker writer flow]]
- **Card**: [[../foam/board/orch-wip-rules|orch-wip-rules]]
- **Date**: 2026-12-10
- **Blocked by**: card `worker-wip-handoff` (flag and command names)

## Summary

Teach the orchestrator skill the new commands and one rule about commands it hands to
the maintainer.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] point 1 | A denied command stays an escalation: the orchestrator never runs it or relays an approval |

## Scope

### In scope

Skill `cda-orchestrator`.

### Out of scope

cdamux code; the `--unguarded` sentence (card `worker-writer-flow`).

## Tasks

Read the shipped CLI help first and use the names it has. Follow skill `cda-writing`.

- [x] Rule: every command handed to the maintainer is a one-liner using
      `git -C <abs path>`; never a `cd` that a later block relies on
- [x] Uncommitted work on the maintainer checkout: spawn with `--from-wip`, then hand
      over the printed cleanup line; the orchestrator does not stash it
- [x] `worker kill --force`: only on a maintainer order naming a blocked worker
- [x] After escalating an ask to the maintainer: `cdamux msg escalated <id>`
- [x] Update the lines that say a blocked worker cannot be killed and that the 15-min
      `error` always follows

## Test plan

- [x] Every command and flag named in the skill appears in the CLI help (checked
      against the clap definitions in `cdamux/crates/cdamux-cli/src/main.rs`; running
      `--help` is denied to workers)
- [x] No contradiction left: search the skill for `kill`, `blocked`, `15 min`

## Verification

- [x] `bash scripts/verify.sh`

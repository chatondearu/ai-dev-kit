# PRD — cdamux workers run the writer flow unattended

- **Status**: approved (maintainer decisions 2026-12-10, final)
- **GitHub**: none (foam-only cards, ADR-016)
- **Date**: 2026-12-10
- **Tags**: #product #cdamux #security

## Problem

A default cdamux Claude worker cannot finish the standard flow its own preamble asks
for. In one orchestrator session on 2026-12-10, thirteen writer-flow actions were denied
or blocked and the maintainer ran six commands by hand:

- no allow rule for `git switch -c`, `git checkout -b`, `git apply`;
- every push refused, because the system git config of the host sets
  `push.autoSetupRemote=true` and the push guard refuses any `push.*` it does not model;
- `gh pr create` denied (the allow rule exists, so the likely cause is the command shape);
- project tools such as `pnpm exec dotenvx` refused, with no way to opt a project in;
- `--unguarded` changes nothing for a Claude worker;
- no supported way to hand uncommitted work from the maintainer checkout to a worker;
- a `blocked` worker cannot be killed, and the 15-min blocked `error` fires although
  the ask was already escalated;
- a `cd` carried across command blocks made a maintainer cleanup hit the wrong checkout.

## Goals

- [ ] A default worker branches, applies a patch, commits, pushes its own branch and
      opens a PR with no denial.
- [ ] A project can opt specific tools into its workers' allowlist.
- [ ] Uncommitted work moves to a worker without touching the maintainer checkout.
- [ ] A blocked or escalated worker can be handled without noise or workarounds.
- [ ] The ADR-019 boundary is not weakened: force pushes, the default branch, other
      branches and bare pushes stay refused.

## Non-goals

- A global `pnpm exec *` (or any open command runner) rule.
- Letting a worker push a branch other than its spawn branch.
- Letting a worker merge.
- Changes to the `orch.sh` merge rules (ADR-016).
- Porting the guard to Rust (issue #534, epic #533).

## Requirements

Numbers follow the maintainer's decisions.

### Card `worker-writer-flow`

- [ ] **Allowlist**: `git switch -c`, `git checkout -b`, `git apply`, `gh pr create`,
      plus anything the worker preamble requires and the template lacks.
- [ ] **1a Push guard** (revised by the maintainer, 2026-12-10):
      `git push -u origin HEAD:refs/heads/<own>` runs even with
      `push.autoSetupRemote=true`. The colon-less `git push -u origin <own>` and a bare
      `git push` stay refused, and the refusal prints the accepted form. Force,
      default-branch and other-branch rules unchanged. The `gh auth setup-git` credential
      helper does not block a push.
- [ ] **2a Project opt-in**: a cdamux config key lists extra command prefixes
      (`allow = ["pnpm exec dotenvx", "dotenvx"]`) merged into that project's worker
      allowlist.
- [ ] **3a `--unguarded`**: lifts the push guard and runs a Claude worker in `default`
      permission mode instead of `dontAsk`, so an unlisted command prompts in the pane.
      Docs match.

### Card `worker-wip-handoff`

- [ ] **4a** `cdamux worker spawn --from-wip` snapshots `git diff HEAD` plus untracked
      files into a patch under `$CDAMUX_HOME`; the worker applies it in its own
      worktree; the maintainer checkout is untouched; cdamux prints a
      `git -C <abs path>` one-liner that cleans it.
- [ ] **5a** `cdamux worker kill --force` works on a `blocked` worker.
- [ ] **5a** `cdamux msg escalated <id>` marks an ask as escalated; the 15-min blocked
      `error` is not sent for it.

### Card `orch-wip-rules` (after `worker-wip-handoff`)

- [ ] **5a** Skill `cda-orchestrator`: commands handed to the maintainer are one-liners
      with `git -C <abs path>`, never a `cd` carried across blocks; documents the
      `--from-wip` flow, `kill --force` (maintainer order only) and `msg escalated`.

### Non-functional

- [ ] Both `worker-settings.json` templates stay identical, and both guard copies too
      (ADR-019 point 3).
- [ ] ADR-019 gets an amendment for 1a, 2a, 3a and the new allow rules.
- [ ] Tests use temp `HOME` / `CDAMUX_HOME` and a throwaway tmux server.

## Assumptions to check (planner, not maintainer decisions)

| # | Assumption | Why |
| - | ---------- | --- |
| A1 | The opt-in is per project in the **user** config: `[worker.projects."<main checkout path>"] allow = [...]`. The maintainer's `[worker].allow` was an example; a repo file is rejected. | 2a says per project; a file in the repo is writable by the worker, which could widen its own allowlist |
| A2 | Only the per-spawn `--unguarded` flag changes a Claude worker; `[agents.claude] unguarded = true` stays ignored. | A config line would silently unguard every worker |
| A3 | `--from-wip` is Claude-only at first. | Sandboxed clients cannot read `$CDAMUX_HOME` |

## Related project memory

- ADRs: [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (boundary, push
  guard, amendments 2026-11-24 and 2026-12-01 are the ones touched),
  [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] (cards, merge rule),
  [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]] (messages),
  [[../foam/decisions/ADR-015-global-and-nested-orchestrators|ADR-015]] (orchestrator)
- Related issues: #534 (Rust worker guards, must port the new rules), #533 (epic).
  Nearby, not duplicates: #522, #479, #277.

## Open questions

None blocking. A1–A3 stand unless the maintainer says otherwise.

## Success metrics

- One worker goes from spawn to open PR with zero denials and zero manual commands.
- Existing refused-push cases are all still refused.

## Implementation pointer

[[../plans/PLAN-worker-writer-flow-permissions|PLAN worker-writer-flow]] ·
[[../plans/PLAN-worker-wip-handoff-cdamux|PLAN worker-wip-handoff]] ·
[[../plans/PLAN-orch-wip-rules-skill|PLAN orch-wip-rules]] (blocked by worker-wip-handoff).

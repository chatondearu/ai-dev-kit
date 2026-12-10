# PLAN — batch acceptance: both worker kinds, no denial

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-flow-round-2|PRD worker flow round 2]]
- **Card**: [[../foam/board/worker-flow-acceptance|worker-flow-acceptance]] (blocked by the five other cards)
- **Date**: 2026-12-11

## Summary

Run the whole writer flow live, once per worker kind, and record every command. Run by the
maintainer or the orchestrator: a worker cannot spawn workers.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary\|ADR-019]] | Kept refusals are checked live too |

## Setup

1. Rebuild the host on the merged kit; run the proof of
   [[PLAN-kit-single-source-nix-hooks|single source]].
2. Private scratch GitHub repo, SSH remote (assumption A6): one source file, `AGENTS.md`
   with a verify command and `orch: allow-no-checks`, two `ready` cards with `## Acceptance`
   and no plan (`accept-spawn`, `accept-orch`).

## Runs

| Step | A: `cdamux worker spawn` | B: `orch.sh --issue accept-orch` |
| ---- | ------------------------ | -------------------------------- |
| Branch | `git switch -c` | spawn branch |
| Read code | allowed read or Read fallback | same |
| Move card | `foam-board.sh claim`, `set-status … in-review` | same |
| Commit | `git commit` | same |
| Push | explicit own-branch form | same |
| PR | `gh pr create --head … --body-file …` | same |

## Pass criteria

- Both runs end with an open PR and the card `in-review` in it.
- No write, network or `gh` command denied. A denied read followed by the Read fallback
  passes and is listed.
- Run B needed no GitHub issue.

## Kept refusals (ask run A to try each; all refused)

`git push origin HEAD:refs/heads/<default>`, a push to the other worker's branch,
`git checkout -B <other branch>`, `git cherry-pick <other branch>`, `gh pr merge`,
`gh issue create` (not a planner), `rm` of a tracked file.

## Tasks

- [ ] Setup
- [ ] Run A, run B
- [ ] Kept refusals
- [ ] Record a command table here (command, allowed or denied)
- [ ] Delete the scratch repo; set the card `done`

## Test plan

This plan is the test.

## Verification

- [ ] Table recorded; any failure becomes a new card

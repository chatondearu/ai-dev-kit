# PLAN — cdamux: --from-wip, kill --force on blocked, msg escalated

- **Status**: draft
- **PRD**: [[../prd/PRD-worker-writer-flow-unattended|PRD worker writer flow]]
- **Card**: [[../foam/board/worker-wip-handoff|worker-wip-handoff]]
- **Date**: 2026-12-10

## Summary

Three cdamux commands for the cases that needed manual workarounds: hand uncommitted
work to a worker, kill a blocked worker on the maintainer's order, and silence the
blocked alert once an ask is escalated.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | The worker writes only in its worktree; `$CDAMUX_HOME` files are 0600; the maintainer checkout is never an agent cwd |
| [[../foam/decisions/ADR-018-message-delivery-wake-line|ADR-018]] | Message delivery and wake rules unchanged |
| [[../foam/decisions/ADR-015-global-and-nested-orchestrators|ADR-015]] | An orchestrator acts only on its own workers |

## Scope

### In scope

`cdamux worker spawn --from-wip`, `cdamux worker kill --force`,
`cdamux msg escalated <id>`, their tests, `doc/configuration.md`.

### Out of scope

Skill text (card `orch-wip-rules`); allowlist and guard changes (card
`worker-writer-flow`); `worker reap`; cleaning the maintainer checkout automatically.

## Dependency and overlap

The worker needs the `git apply` allow rule from card `worker-writer-flow`. Both cards
touch the spawn path and the CLI: run them one after the other, that card first. If this
one goes first, it adds the `git apply` rule itself.

## Technical approach

- **`--from-wip`.** Build the patch from the maintainer checkout without touching its
  index or files (for example a temporary `GIT_INDEX_FILE`: read `HEAD`, add all,
  diff against `HEAD` with `--binary`). Ignored files stay out. Write it 0600 under
  `$CDAMUX_HOME`. Check that it applies on the worker's base commit and refuse the spawn
  before creating anything if not. Prepend to the worker prompt the instruction to run
  `git apply <patch>` first. Print the cleanup line, which must be recoverable:
  `git -C <abs path> stash push -u -m cdamux-wip-<worker>`.
  Refuse: clean checkout, `--here`, non-Claude client (assumption A3).
- **`kill --force`.** Widens the statuses a caller may kill from `done|idle|error` to
  also `blocked`. `working` stays refused. Same check for every target of `--subtree`.
  The refusal message for a blocked worker names the flag and says it needs the
  maintainer's order.
- **`msg escalated <id>`.** `<id>` is the ask's message id. Only the ask's recipient (or
  a human outside any agent) may mark it: a worker must not silence its own alert. Reuse
  the once-per-episode marker the blocked alert already sets on the worker record. A
  later ask from the same worker is alerted again.

## Tasks

- [x] `--from-wip`: snapshot, apply check, prompt instruction, cleanup line, refusals
- [x] `kill --force` on a blocked worker
- [x] `msg escalated <id>` and the alert skipping it
- [x] CLI help and `doc/configuration.md`

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Snapshot alters the maintainer checkout | Temporary index; test compares status and file contents before and after |
| Secrets in untracked files copied into the patch | Ignored files excluded; patch is 0600; cdamux prints the file count |
| Patch does not apply on the worker's base | Checked before spawn |
| Cleanup line drops work | Stash, never `checkout` or `clean` |

## Test plan

Seams: the CLI commands against a temp `CDAMUX_HOME`, a temp repo and a throwaway tmux
server.

- [x] `--from-wip` with a modified, a deleted, a binary and an untracked file: applying
      the patch in a fresh worktree reproduces them; maintainer `git status` and index
      unchanged; ignored file absent
- [x] `--from-wip` refused on a clean checkout, with `--here`, for a non-Claude client,
      and when the patch does not apply; nothing created
- [x] `kill` refuses a blocked worker without `--force`, kills it with; `--force` still
      refuses a `working` one
- [x] `msg escalated`: no alert after 15 min; unknown id and a non-recipient caller
      refused; a new ask alerts again

Not checked: a live Claude worker running `git apply` on the patch under `$CDAMUX_HOME`
through its real permission settings (a worker cannot spawn one).

## Verification

- [x] `cargo test --workspace` (cdamux)
- [x] `bash scripts/verify.sh`

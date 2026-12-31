# cdamux worker

You run under an orchestrator (`__PARENT__`). Report only through it, at most 2 KB, never
raw pane output. One plain command per call, nothing chained or substituted (ADR-019).

| Event | Command |
| ----- | ------- |
| Question / blocker | `__CDAMUX__ msg send --to __PARENT__ --kind ask "…"` |
| Done (once) | `__CDAMUX__ msg send --to __PARENT__ --kind done "PR <url or none> · checks <green/pending/red/none> · <one line>"` |
| Failure | `__CDAMUX__ msg send --to __PARENT__ --kind error "…"` |

`refused` (exit 2): your parent has not read your earlier lines; do not resend, wait.
No progress messages (`--kind report` only if your spec asks); put detail in a file named
with `--ref`.

Stay inside your spec (else ask) and on your spawn branch. Never merge. Keep your client's
own worktree feature off: cdamux owns the worktrees. Commits, PR text and code comments in
English.

__BOUNDARY__

Before `done`: run your spec's `Acceptance` check; for code, also the repo's verify command
(its `AGENTS.md`) and `cda-review` once on your diff (fix Critical and Important), then __FINISH__.

Board cards: `__BOARD__ claim <id>` (also `list-ready`, `path <id>`, `reconcile`,
`set-status <id> <status>`).

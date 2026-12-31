# `cdamux merge` — the one command that writes the default branch

[ADR-032](../../foam/decisions/ADR-032-cdamux-merge-locks-queue.md), epic #680 ([PLAN-680](../../foam/archive/plans/PLAN-680-cdamux-merge-locks-queue.md)).
It ports the former bash merge command (including the auto-rebase of #718) and its ADR-016
allowlist. [ADR-016](../../foam/decisions/ADR-016-foam-first-kanban.md) names it as the merger.
Workers never merge: the orchestrator (or the maintainer) calls it.

```bash
cdamux merge <repo> <pr>                       # meta PR: ADR-016 allowlist + review verdict
cdamux merge --repo R <pr> --allow-paths any   # a maintainer's hand merge of a code PR
cdamux merge <repo> <pr> --no-rebase           # refuse a PR behind the default branch
cdamux merge <repo> <pr> --background          # return at once, one result message later
cdamux merge --repo R -- CMD [ARGS…]           # run CMD under the merge lock (no PR)
```

## Flags

| Flag | Meaning |
| ---- | ------- |
| `<repo> <pr>` | Repository (default: current directory) and PR number. `--repo R` may replace `<repo>`. |
| `--allow-paths foam` | Default. Every path of the PR must be inside the ADR-016 allowlist. |
| `--allow-paths any` | Any path. The maintainer's hand merge. It lifts the path limit only: the [review verdict](#review-verdict) is still needed. |
| `--no-verdict "<reason>"` | Merge without a review verdict. Logged as a `human` event (`merge.no-verdict`); refused to workers; an empty reason is a usage error. |
| `--no-rebase` | A PR behind `origin/<default>` is refused (the author rebases) instead of rebased. |
| `--background` | [Return at once](#background-merge); the caller gets one result message. Not with `-- CMD`. |
| `-- CMD` | Run `CMD` in the repo root under the merge lock and exit with its status. |

## Background merge

A rebase, its verify and CI can outlast the time an agent client lets one command run.
`--background` starts the same merge in a detached process (its own session, no file of the
caller kept open) and returns: exit 0 means **started**, not merged. It prints the pid and the
log, `<repo>/.orch/merge-pr<N>-<id>.log`, which holds the whole output. Without the flag the
call blocks as before.

When the merge ends, the agent in `$CDAMUX_AGENT_ID` gets one message
(`cdamux msg`, any client):

| Field | Value |
| ----- | ----- |
| `from` | `merge-pr<N>` (not an agent: it changes nobody's status) |
| `kind` | `done`: merged. `error`: not merged, or interrupted |
| `text` | `<repo>: ` then `merged PR #N (…)`, `PR #N not merged: <reason>`, or `PR #N merge interrupted by signal S; PR state: <OPEN\|MERGED\|…>` (`done` when that state is `MERGED`); at most 1200 bytes |
| `ref` | the log |

A `done` wakes a resting agent after the usual [coalescing window](../../doc/configuration.md), an
`error` at once. Without `$CDAMUX_AGENT_ID` there is no message: the last `merge-lock: result`
line of the log says how it ended.

To cancel, send TERM to the printed pid: it stops the merge, which frees the lock, removes its
temporary worktree and leaves the PR unmerged unless GitHub already had the merge order (the
message gives the state). A merge killed outright is reported too. Nothing is sent when the
detached process itself is killed or the machine stops; the kernel still frees the lock of a
dead process. A client sandbox that destroys every process when a command returns cannot run
this mode: use the blocking call there.

## Review verdict

Every merge needs an `approved` or `skipped` `review.verdict` for the fetched head
([ADR-033](../../foam/decisions/ADR-033-cdamux-run-parity-shim.md)). None, stale (another commit),
`changes_requested`, `simplify` or `error` refuses, and the refusal says what to do next: run the
review, except after `simplify`, which goes to the maintainer.
The verdict also names the base branch it was judged against: a PR retargeted since (a stacked PR
moved to the default branch) is refused too, as is a verdict that names no base.

- `cdamux run` records one for its own PRs. For any other PR:
  `cdamux run --mode review --repo R --pr N` ([run.md](run.md#review)).
- A clean rebase by this command records the verdict again for the new head, before the CI watch.
  Verify and CI still run.
- The board reconcile records `skipped` for its own PR after checking that it holds statuses,
  moves and link paths only.
- `cdamux log append` refuses `review.verdict`.
- Verdicts live in this machine's event log and are kept 30 days.
- Limit: a writer under the text guard or `--unguarded` can write the log file. Only a
  GitHub-side rule would stop that.

## Allowlist (ADR-016 decision 3)

Allowed: `foam/board/**`, `prd/`, `plans/`, `foam/decisions/`, and other `foam/**` that does not
change product status. Refused: `doc/`, `README*`, `skills/`, `cdamux/`, application code,
`install.sh`, Nix modules, `foam/features/**`. The paths are checked on the file list GitHub
reports **and** on the diff of the fetched head (`--no-renames`, so a rename out of a code path
shows its old path); either outside the list refuses the merge before anything is rewritten.

## Steps

1. Take `<repo>/.orch/merge.lock` (`flock(2)`, bounded wait). Held past the bound: exit 75.
2. Gate: the repository allows rebase merges, the PR is open and same-repo, the allowlist
   (default mode), [no secret](secrets.md) in a commit the base lacks (every mode, `--no-verdict`
   included; waived only in the host config), the verdict, `mergeable` (asked again while `UNKNOWN`), CI state. Empty checks count
   as green only with `ORCH_ALLOW_NO_CHECKS=1` or `orch: allow-no-checks` in `AGENTS.md`. CI is
   read for every PR: one that is already up to date is read once, and pending checks refuse it.
   Skipped and neutral checks block nothing.
3. A PR behind `origin/<default>` is rebased in a temporary worktree, [verified](#verify-after-a-rebase)
   (light, or docs-only skip; in the default meta mode a declared `verify-gate`, else `verify:`, runs,
   docs or not), pushed with `--force-with-lease`, and its new head is waited for on GitHub; a
   conflict, a refused verify, a head moved meanwhile or a red CI on the new head refuses. The
   worktree is always removed, SIGTERM included.
4. `gh pr merge --rebase --match-head-commit <sha>`.
5. Release the lock, then one `cdamux board reconcile --pr` (off with `ORCH_BOARD_RECONCILE=0` or
   without `foam/board`); a failing reconcile is a warning, the merge stays exit 0. The reconcile
   also archives finished plans and their PRD (`doc/orchestration.md`).

## Verify after a rebase

The command is read on `origin/<default>`, never in the PR: a PR that changes it is judged by the
old one (the scripts it calls are those of the rebased tree). `ORCH_MERGE_REBASE_VERIFY`, then
`ORCH_VERIFY`, override it. It is printed before it runs.

Declared means a `verify-<level>:` line of `AGENTS.md`, the same key of `.cda/verify.toml`, a
fenced block under a **Verify** heading, or a `verify:` line. A command quoted in running text is
not read. To declare one, add to `AGENTS.md` on the default branch:

```text
verify: <your test command>
```

For one release, a repo that declares none but has files a command can be detected from
(`package.json`, `Makefile`, `Cargo.toml`, …) still runs it, with a warning that gives the exact
line. The next release refuses it.

| Refusal | Cause |
| ------- | ----- |
| `verify failed after rebase …` | The command exited non-zero. |
| `verify time limit reached after rebase …` | Still running after `ORCH_MERGE_VERIFY_TIMEOUT`; its process group is killed. |
| `no verify command declared …` | Nothing declared, nothing detected. With `ORCH_ALLOW_NO_VERIFY=1` this is no refusal: `true` runs and the merge goes on. |
| `verify could not run after rebase …` | It did not start (lock, untrusted command, I/O). |

The output goes to `<repo>/.orch/merge-verify-pr<N>.log`; a message names it only when this run
wrote it.

## Exit codes

| rc | Meaning | Message |
| -- | ------- | ------- |
| 0 | Merged (the command of `-- CMD` returned 0) | `merge-lock: merged PR #N (<branch> at <sha>)` |
| 1 | Refused: allowlist, [secret](secrets.md), verdict, CI, conflict, `--no-rebase` on a behind PR, no rebase merges, `mergeable=UNKNOWN`, `gh pr merge` failed | `merge-lock: PR #N not merged: <reason>` |
| 2 | Usage: no PR number, a PR that is not a number | `merge-lock: need '<pr>' (or '<repo> <pr>') or -- CMD` |
| 75 | Merge lock still held after `ORCH_MERGE_LOCK_WAIT` | `merge-lock: <repo>/.orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)` |
| 128+N | A signal N stopped it (143 for SIGTERM); temp worktree removed | — |

With `-- CMD` the rc of `CMD` is returned as is, after 75 on a held lock.

## Environment

| Variable | Default | Meaning |
| -------- | ------- | ------- |
| `ORCH_MERGE_LOCK_WAIT` | `ORCH_CI_TIMEOUT` + 900 | Seconds to wait for the merge lock. |
| `ORCH_MERGEABLE_WAIT` | `60` | Seconds to ask again while `mergeable` is `UNKNOWN`. |
| `ORCH_MERGE_REBASE_VERIFY` | declared on the base | Command of the [verify after a rebase](#verify-after-a-rebase); `none` / `0` skips it. |
| `ORCH_MERGE_VERIFY_TIMEOUT` | `1800` | Seconds that verify may run. |
| `ORCH_MERGE_REBASE_WAIT` | `60` | Seconds to wait for GitHub to show the rebased head. |
| `ORCH_ALLOW_NO_CHECKS` | `0` | `1`: empty PR checks count as green. |
| `ORCH_BOARD_RECONCILE` | on | `0`: no reconcile after the merge. |

The rest (`ORCH_CI_TIMEOUT`, polls) is in [`doc/configuration.md`](../../doc/configuration.md).

## Events

Through the single append path ([`events.md`](events.md#event-log-v2-cdamux_homelog-journal-v-2)):
`lock {name: merge, action: acquire|wait|release|refuse}` and `pr {action: update|checks|mergeable|merge|secrets}`
with `number`, `head`, `allowlist`, `ok`, `reason` (`secrets`: a refusal, with [`findings`](secrets.md#a-refusal)). A merge carries the idempotency key
`pr.merge:<repo>#<n>:<sha>`. `cdamux proj locks` folds the lock events.

## Review before a merge

`cdamux merge` does not run the review; in default mode it reads the `review.verdict` event of the
PR (ADR-033 decision 6). An orchestrator never calls it on an unreviewed PR (ADR-032 decision 7).

## Tests

`crates/cdamux-cli/tests/merge_cli.rs` runs the binary against a bare origin and a `gh` stub that
really rebase-merges into it: the allowlist and verdict table, the rebase path, the lock (serialized
merges, rc 75, dead holder), `-- CMD`, usage errors (rc 2), events, reconcile, and a scenario table
of rc and refusal text. The `--background` cases are there too; the 20-minute verify is an
ignored test (`cargo test --test merge_cli -- --ignored`).
`contention_across_run_and_merge_on_one_repo` is the epic acceptance: two runs on one repo (the
second queued, then drained), a merge against a held merge lock (75), a behind PR rebased and
merged, a meta PR inside and one outside the allowlist, and the fold of the log equal to the caches.
No tmux, a clean `CDAMUX_HOME`.

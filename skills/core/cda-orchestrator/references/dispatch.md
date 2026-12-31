# Dispatch and queue

## Planner worker

After GO, spawn a planner (`--tier large`) — do not write issues/PRD/plans yourself:

```markdown
Goal: create issue(s), PRD, plan(s) per cda-dev from the approved breakdown
Scope: foam/ (incl. foam/prd, foam/plans) + gh issues only; search open issues first (no duplicates)
Out of scope: implementation, commits in product code, merge
Acceptance: issue numbers exist with plan or fast-lane brief linked
Messages: no report; ask, error, one done
Report: issue numbers (and PRD/plan paths)
```

Then dispatch those issues (`cdamux run --queue` or `worker spawn`).

## `cdamux run` sub-run

One `cdamux run --queue` call per repo with every issue,
**in the background** (Claude Code `run_in_background`; elsewhere `setsid … &`):
it runs for long. Up to three issues run at once (its own and queued ones together);
put `ORCH_MAX_PARALLEL=1` in front to run them one at a time.

```bash
ORCH_GUARD=text cdamux run --queue --repo <repo> --issue 12 --issue 15
```

Every `cdamux run` that launches an agent (`--issue`, `--mode`, `--watch`, `drain`)
needs `ORCH_GUARD=text` for now: run agents cannot use the default sandbox guard.
It covers Claude only; any other client needs `ORCH_UNGUARDED=1` (no boundary: ask
the owner first). A queued job runs under the lock holder's guard.

```bash
cdamux worker spawn <name> --repo <path|project> --prompt-file <spec.md>
```

Several issues of one repo → one `cdamux run --queue --repo` call (background).
When another run holds the lock, `--queue` queues the job for it, prints
`queued for run <id>` and exits 0 (below). This turn does not start another
`cdamux run` and does not sleep. Never spawn workers on a held lock. Respect
`[orchestrator].max_workers`: on the cap error, run `cdamux worker reap`, retry
once, then wait or report — no retry loop.
On the `low disk` error, run `cdamux worker clean` (finished work only; lists without
removing when it says dry run) and retry once; still low → report to the owner.
Report per project (repo → workers → PRs); refs, not pasted transcripts.

A `cdamux run` heartbeat is a `report` every 300 s. A cdamux with the wake policy
(`cdamux msg due` exists) lets them ride the next wake. On an older cdamux each
one wakes you: put `ORCH_HEARTBEAT_SECS=1800` in front of the launch line.

## Held lock and queue

Per-repo lock held: another run already holds `.orch/orch.lock` (without `--queue`
that is exit **75**). `--queue` writes the job to `.orch/queue/`, prints `queued for run <id>`,
sends you one `kind=report` (`queued job <job> for run <id>`) and exits 0
(ADR-020 amendment 2026-12-11). The holding run drains the job into its pool;
that job's `done` / `blocked` / `error` lines come to **you**, not to the
holder's parent, then one `report` `job <job> finished in run <id>`. An issue
or PR already owned by a run gets one `report` `#N not queued: already in run
<id>`: its outcome goes to whoever dispatched it first. A queued issue held by
an open `Blocked by:` gets one `error`. If the holder dies, the job stays queued:
run `ORCH_GUARD=text cdamux run drain --repo <repo>` in the background (`cdamux proj locks` shows
holders and queued jobs). A queued job does not carry `--graph-plan`, so that run is
never queued. When the job cannot be queued (`--graph-plan`, unwritable queue)
the command waits for the release (`ORCH_QUEUE_WAIT_SECS`, default 4 h) and run
once; still held → exit 75. On Linux the `lock held` line names the holder pid and
command; a command that is not a `cdamux run` is a leftover process
keeping the lock: escalate it, do not kill it.
This turn does not retry and does not `sleep`. Never spawn workers
for those issues as a fallback: two workers on one issue race each other's PRs.

## Correcting a running agent

One message per worker (`done` / `error`) reaches your inbox. A `cdamux run`
worker is print mode and does not read that inbox. While its implement or fix
agent runs, send one correction to its task:

```bash
cdamux proj tasks                     # `<task-id> · <status> · <title> · #<issue>`
cdamux task steer <task-id> "<correction>"
```

It stops that attempt, appends the text, and continues once at the same tier. A
steer outside an implement or fix agent is dropped; a second one stops the run.
A second correction, or one after the run has ended, is `pr-fix`.

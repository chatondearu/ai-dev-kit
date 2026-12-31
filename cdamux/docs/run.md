# `cdamux run` — one issue from a worktree to an open PR

[ADR-031](../../foam/decisions/ADR-031-cdamux-run.md), epic #679 ([PLAN-679](../../foam/archive/plans/PLAN-679-cdamux-run-core.md)).
`cdamux run` is the Rust engine that replaced the former bash harness
([ADR-033](../../foam/decisions/ADR-033-cdamux-run-parity-shim.md), epic #681). After "open the PR" it
ships the PR ([Ship](#ship)). The bash entry points are removed (#767): use `cdamux run` (and its
`--queue`, `--watch`, `drain`, `gate-batch`, `cleanup`, `--mode` forms) and `cdamux merge`.

```bash
cdamux run --repo R --issue N            # one issue: worktree → implement → verify → fix → open PR → ship
cdamux run --repo R --issue N --dry-run  # print the resolved plan, spawn nothing
cdamux run --repo R --mode pr-fix --pr N # fix an open same-repo PR (epic #681)
cdamux run --repo R --mode review --pr N # review a PR and record the verdict `cdamux merge` needs
cdamux run drain [--repo R]              # run the jobs queued behind the run lock (ADR-032)
cdamux run --repo R --mode headless --prompt TEXT   # one agent + verify loop on R, no issue, PR or worktree
cdamux run cleanup [--repo R] [--apply] [NAME...]   # list (default) or remove leftover .orch/worktrees
```

Every command that launches an agent needs `ORCH_GUARD=text` today: see
[Agents of a run](#agents-of-a-run).

## Flags

| Flag | Meaning |
| ---- | ------- |
| `--repo R` | Repository (default: current directory). |
| `--issue N` | Issue number, or the slug of a foam card. Required unless `--mode`. Repeat it to run several under one run lock: each issue is a child `cdamux run --under-run`, `--max-parallel` at once. A held issue (open blocker) is skipped with `orch: holding #N (...)`; none left is exit 1. Ends with one `summary #N done\|blocked` line per issue; exit 1 when any is blocked or held. |
| `--fail-fast` | Several `--issue`: no new issue starts after the first failure; running ones finish; exit 1, no summary. |
| `--force-clean` | Remove the worktree of an issue (or of `--mode pr-fix`) that ended done (default: kept). Same as `ORCH_FORCE_CLEAN=1`; a queued job carries it. |
| `--graph-plan FILE` | One `--issue` only (else exit 2). The plan's tasks (`{issue?, tasks: [{id, prompt, paths?, deps?, tier?}]}`) are created with `task plan` (ADR-029), then the agent runs each in the issue worktree in `deps` order and may only touch its `paths` (a prefix, or a `*` suffix; else the issue is blocked, exit 1). `.orch/graph-plan-complete` then tells the issue run to do review, PR and CI only. A missing file exits 1, a plan for another issue or a bad `tier` exits 1. `--dry-run` prints `graph-plan issue=N file=F` and the file. Differences from bash: tasks always run one at a time (`ORCH_GRAPH_PLAN_PARALLEL` is ignored), and the integrator agent does not run. |
| `--sandbox` | Not supported (the old bwrap switch): refused with exit 2; put the client's own sandbox flags in `--agent` ([ADR-033](../../foam/decisions/ADR-033-cdamux-run-parity-shim.md) decision 8). |
| `--agent CMD` | Client of the run and its flags ([agents of a run](#agents-of-a-run)); default `$ORCH_AGENT`, then the client resolution of [`client-parity.md`](client-parity.md). |
| `--dry-run` | Print repo, branch, worktree, PRD, epic, constraints, `max_iter`, client, tier (worker, then `tier[reviewer]` and `tier[verifier]`), the `verify` lines and `spec_ref`/`lane`; write nothing. Exit 1 when the issue has no spec. |
| `--mode pr-fix --pr N` | Fix open PR `N` instead of an issue. `--mode` conflicts with `--issue`, `--pr` needs `--mode`. |
| `--mode review --pr N` | Review open PR `N` and record its verdict ([review](#review)). `--queue` and `--force-clean` are refused (exit 2). |
| `--mode headless` | One agent and a verify loop: needs `--prompt TEXT` or `--prompt-file FILE`, a non-empty prompt, an agent (same resolution as `run --issue`: `--agent`, `ORCH_AGENT_WORKER`, `ORCH_AGENT`, parent session, first CLI on `PATH`), and `--repo` (default cwd); `--pr` is refused (exit 2); `--max-iter N` (default `$ORCH_MAX_ITER`, 10); `--dry-run` prints agent, repo, verify, prompt path and stops. Its agent is [guarded](#agents-of-a-run). The prompt goes to `<repo>/.orch/headless/prompt.md`; the loop is the one below (verify at `slice`, then the grounding verifier unless `ORCH_GRAPH_VERIFY=0`). No run lock, no PR. Exit 0 done, 1 cap, 2 usage, 4 stopped, 5 blocked. `--sandbox` (the old bwrap switch) is refused with exit 2: put the client's own sandbox flags in `--agent`. |
| `cleanup [--apply \| --dry-run] [NAME...]` | Lists what `git worktree remove --force` would remove under `<repo>/.orch/worktrees` (dry-run by default); `--apply` removes. An entry without `.git` is skipped, names with a path separator are ignored. Exit 0. |
| `--queue` | Run lock held: queue the job for the holder instead of exiting 75 (`--mode pr-fix`, ADR-032). |
| `--max-parallel N` | Workers the lock holder runs at once, its own issues and queued jobs together (default `$ORCH_MAX_PARALLEL`, else 3). |

Environment (names kept from the former bash harness): `ORCH_AGENT`, `ORCH_MAX_ITER` (loop cap, default 10),
`ORCH_VERIFY` (verify command override), `ORCH_SILENT_GRAPH_SECS` (silence bound, seconds, a fraction
in tests), `ORCH_HEARTBEAT_SECS` (default 300, only with `CDAMUX_AGENT_ID`), `ORCH_UNGUARDED=1`,
`ORCH_MIN_FREE_GIB`, `ORCH_WORKER_PROMPT`, `ORCH_RUN_ID`. `[run.watchdog]` in `config.toml` sets the
silence bound per phase when `ORCH_SILENT_GRAPH_SECS` is unset (default 900 s).

## The loop

1. Worktree `.orch/worktrees/<issue>-issue-<issue>` on branch `feat/<issue>-issue-<issue>`, from
   `origin/<default>`; the spec is resolved once as `spec_ref` (`cdamux task pick`).
2. **implement** (hop 1), then **verify** at level `slice` (and `pr` once green, when declared).
3. Verify `product` failure: one **fix** hop at the same tier and model, effort one step up (ADR-024 §2), with the tail of the failed log, then
   stop. `hostlab` failure: blocked, never retried. The loop never raises the tier.
4. Green loop: if no PR exists for the head, one agent step opens it with
   `git push origin HEAD:refs/heads/<branch>` and `gh pr create --body-file .orch/pr-body.md`, the
   forms the text guard accepts. A PR merged mid-run ends the run as done.
5. [Ship](#ship), on an open PR.

## Ship

1. **Grounding verifier** (a `verify` task; off with `ORCH_GRAPH_VERIFY=0`; prompt `verifier.md`).
   One fix hop, then `blocked: quality: grounding verifier failed` (rc 4). A missing prompt blocks
   (rc 5).
2. **Review gate** by diff class (below). Then `verify-gate`, when the repo declares one and
   `ORCH_VERIFY` is unset (log `.orch/gate-verify.log`); a red gate blocks before CI and merge. A meta
   PR rebased by `cdamux merge` is re-verified at that level.
3. **CI watch** (`cdamux pr watch`): a red, absent or timed-out CI blocks. A PR merged by the
   maintainer during the watch ends done.
4. **Merge**, for a PR inside the ADR-016 allowlist only: [`cdamux merge`](merge.md), which checks the
   verdict against the head sha, then reconciles the board. A code PR ends `in-review` (rc 0).

### Review gate

A `kind=review` child task and a `review.verdict` event (`approved`, `changes_requested`, `skipped`,
`simplify`, `error`) that carries the head sha it judged. An independent reviewer (fresh agent, `reviewer.md`)
runs above 50 changed lines (`ORCH_REVIEW_MIN_LINES`), on a binary file, or when the diff touches a
risk path (`ORCH_REVIEW_RISK_PATHS`, default `cdamux/crates`, `scripts`, `.github`, `hooks`); else the
verdict is `skipped` with the diff class as reason. `changes_requested` gets one fix hop and one
re-review, then `blocked: review: changes_requested`. No verdict, an unreadable one, a crashed
reviewer or a stale sha is `error`: blocked at once, no fix hop.

A blocking point carries a failure scenario or a fix. The prompt names the round (`{{ROUND}}`): one
more than the earlier heads of the PR that got `changes_requested` or `simplify` since its last
`approved` or `skipped`, so reviewing the same head again is not a new round. A push after an approval
starts at round 1, where a point already carded can block again: strict by choice, new code gets a
full review. From round 2 only data
loss, a security hole or an unmet acceptance criterion blocks, and none of them is ever a card; the
reviewer lists the other points under `#### Cards` and approves,
and the end message says `make board cards from `` `#### Cards` `` in <log>` (cdamux creates none;
the log is under `.orch/run/`, so it outlives `--force-clean`).
From round 2 it may also write `simplify` (the design keeps producing cases): blocked, no fix hop,
and `cdamux merge` refuses it. Full rules: skill `cda-review`.

The verdict file is in a private temp directory, outside the worktree. Under `ORCH_GUARD=text` the
reviewer's settings add one rule to the [worker allowlist](#agents-of-a-run), `Edit` of that file,
and the reviewer writes it with the Write tool.

## review

`cdamux run --mode review --pr N` runs the [review gate](#review-gate) on a PR no run opened: the
same diff classes, a fresh reviewer on a throwaway checkout of the head, the verdict only from its
file. No fix step, one reviewer per call, no run lock, no push, comment or merge. The verdict names the
commit read before the review and the PR's base branch; a new commit or a retarget needs a new
review. It prints the verdict and the findings file (`.orch/run/pr-N-<pid>-review-1.log`). The
reviewer is `--agent`, `ORCH_AGENT_REVIEWER`, `ORCH_AGENT`, the parent session, else the first CLI
on `PATH`.

**The reviewer only reads**: nothing of the PR runs; verify and CI are the merge command's job.
`ORCH_GUARD` and `ORCH_UNGUARDED` do not apply. Claude only (another client is refused), started
with `--restricted --strict-mcp-config --tools Read,Grep,Glob,Write --permission-mode dontAsk` and
settings that allow one write, the verdict file (a Claude Code without these flags ends in
`error`). It starts in a private temp directory holding the diff and the commit list, the checkout
being an extra directory made with git hooks off.

Workers are refused (an orchestrator is not), as are forks and PRs that are not open. Exit 0
`approved` or `skipped`, 1 otherwise, 2 refused before the review (nothing recorded).

## Frontier and watch

`cdamux task create --body` turns `Blocked by:` lines into `task.edge depends`; `cdamux task frontier`
lists what is ready and why the rest waits. `run` and `run --watch` do not use those edges: they read
the issue's `Blocked by:` line live through `gh`. A blocker that cannot be read holds the issue.

`cdamux run --watch [--once] [--dry-run]` is one Ready-pickup tick, not a daemon; without `--once` it
repeats every `ORCH_WATCH_POLL_SECS` (60). It lists the Ready cards by priority, skips those with the
`triage:ready-for-human` label, an open blocker, an open PR on the issue branch or no resolvable spec,
claims up to `ORCH_MAX_PARALLEL` (default 1) with a lease (`ORCH_WATCH_LEASE_SECS`, 6 h) and runs them
through the queue. Every skipped card has its reason on stderr; a failed lookup skips (fail closed).
It needs `--agent` or `ORCH_AGENT` (exit 2). Run it from the global orchestrator pane or a timer.

## pr-fix

`cdamux run --mode pr-fix --pr N` fixes an open same-repo PR with trusted feedback or red CI;
with neither it is done without an agent. It refuses a fork, a head on the default branch, a merged or
closed PR and a diverged head. It also refuses, before creating a worktree, when another worktree
(often the one its issue run kept) has the PR branch checked out, and names it: remove that worktree
or switch its branch, then run again. Only trusted feedback reaches the prompt, as quoted data. The tree is
verified as untrusted (allowlisted commands only), pushed through the worker helpers (https / ssh
origin only), and `.orch/pr-fix-summary.md` is posted as a comment. Then the [review
gate](#review-gate) (one fix hop) and the CI watch: done needs both, and a `MERGEABLE` PR. It never
merges. Exit 0 done, 1 blocked, 2 usage, 4 steered twice. The agent (`--agent`, `ORCH_AGENT_PR_FIX`,
`ORCH_AGENT`, parent session, first CLI on `PATH`) is resolved before the lock; a queued job carries
it. `--dry-run` prints `pr-fix pr=N dry=1` and the verify lines.

A blocked run names its cause:

- After an agent hop, the review fix included, uncommitted files, a stopped rebase or merge, or a
  worktree no longer on the PR head branch end the run before verify. cdamux never commits for the
  agent. Files under `.orch/` and ignored files do not count.
- An agent that gives up (denied command, question) writes why to `.orch/pr-fix-blocked.md`; the
  run quotes it and does not verify, push or review after it. What the agent pushed itself stays.
- An empty prompt is refused before the checkout.
- A kept worktree with uncommitted files, including ones verify rewrote, is refused before the
  agent starts: commit or remove them, then run again.
- An agent that exits with no commit, no summary and no note is quoted, with the path of its log.

An issue body with `orch: allow-no-verify`, from an `OWNER`/`MEMBER`/`COLLABORATOR`, lets an issue
run without a verify command (ADR-006).

## Agents of a run

Issue runs, pr-fix and headless all launch their agent through `launch::launch` (#959): tier flags,
print mode, the boundary of `$ORCH_GUARD` and the trust preflight.

- `ORCH_GUARD=text` is needed today, for Claude only. The default guard, `sandbox`, is refused:
  run agents have no agent id yet. Any other client needs `ORCH_UNGUARDED=1` (no boundary).
- `--agent` names the client and its flags (`claude`); cdamux adds the print arguments. Do not add
  a print subcommand (`codex`, not `codex exec`). A shell command that is no known client needs
  `ORCH_UNGUARDED=1`.
- Claude must trust the repository (run `claude` in it once).
- A queued pr-fix job does not carry `ORCH_GUARD` or `ORCH_UNGUARDED`: it uses the lock holder's.
- The agent's output goes to a log, named on stderr (`.orch/headless/<role>.log`,
  `.orch/run/pr-<N>-fix-agent-<hop>.log`), no longer to the terminal.

## gate-batch

`cdamux run gate-batch PR...` merges the PR heads, in order, into `integration/<run id>` in a
throwaway worktree and runs `verify-gate` once. On red it checks the base, then adds one PR at a time.
It never writes the default branch or a PR branch. Stdout: `integration: <branch>`, then
`verdict PR #<n> pass|fail|unknown`. Exit 0 all pass, 1 fail, 2 usage, 3 merge conflict.

## Board reconcile

`cdamux board reconcile [--write|--pr]` moves an `in-progress` or `in-review` card whose PR merged to
`done`. `--pr` lands the `status` / `updated` lines as one foam-only PR under the merge lock and closes
the issues; `cdamux merge` runs it after a successful merge (`ORCH_BOARD_RECONCILE=0` skips it).

## Exit codes

| rc | Meaning | `agent.exit.class` / `verify.end.class` | Message on stderr |
| -- | ------- | ---------------------------------------- | ----------------- |
| 0 | Done: PR checks green and in review, merged (meta PR), or merged by the maintainer mid-run | `ok` | `done: PR #N merged (ADR-016 allowlist)`, `done: PR #N checks green, in-review …` |
| 1 | Iteration cap reached, no PR after the open-PR step, or a ship stop (review, CI, merge) | — | `no PR for branch …`, `blocked: review: changes_requested` |
| 2 | Usage: no client resolved, bad flag | — | `run: …` |
| 4 | Stopped: agent crash (`infra`), second failed verify (`quality`), or a second steer | `infra`, `product`, `steered` | `blocked: infra: agent exited N`, `blocked: infra: agent did not start: <why>`, `blocked: quality: verify failed; parent decides the next tier`, `blocked: steered twice; parent decides` |
| 5 | Blocked by the host lab (daemon, compose, containers, lab up/down) | verify `hostlab` | `blocked: …` |
| 6 | Silent agent stopped by the watchdog; the next hop is skipped | `silent` | `silent implement 1/10 (900s)` |
| 75 | Run lock held by another run; no worker started | — | `orch: lock held by run <id> (<path>)` |
| 78 | Drain child only (`--under-run`): launch refused before any agent started; the job stays queued | — | the refusal's own message |

A launch refusal (guard, client version or key, trust, settings) is never `agent exited 127`: the
message carries its reason (a verifier that did not start is `blocked: verifier did not start: <why>`,
rc 5). A guard setting that can never launch the client is refused with rc 1 before a worktree is
made or a card is claimed. So is a run of issues (`--issue`, `--watch`) when the kit's
`foam-board.sh` is not found: the `cda-kanban` skill must be linked in the Claude config dir
(`install.sh --claude`); with `ORCH_UNGUARDED=1`, any copy `--watch` would use also counts.

Exit 75, `--queue` and `--max-parallel` apply to `--issue` and `--mode pr-fix` alike (both take the run
lock; `--issue` queues a `ready-pickup` job) and to `run drain`. Rc 7 is the loop code of an agent stopped
by a steer; `cdamux run` ends a steered run with 4 and never exits 7 (`run_steer::RC_STEERED` is
internal).

## Run lock and queue ([ADR-032](../../foam/decisions/ADR-032-cdamux-merge-locks-queue.md))

One run per repo at a time. `cdamux run` (and `run drain`) takes `<repo>/.orch/orch.lock`
(`flock(2)`, the run id in `orch.lock.run`; without `flock(1)` on PATH, the mkdir + owner-pid
`orch.lock.d/` fallback with dead-pid takeover). The lock fd is not inherited: an agent never outlives the
holder's release with the lock. A held lock exits 75 (`orch: lock held by run <id> (<path>)`).

- `--queue` writes the job to `<repo>/.orch/queue/<job>.json` (atomic rename) and prints
  `queued for run <id> (job <job>)`, exit 0. A job is data: env keys are an allowlist, ids a pattern;
  a rejected file goes to `queue/bad/`. A job carries only `ORCH_AGENT`, `ORCH_MAX_ITER`,
  `ORCH_FORCE_CLEAN`, `ORCH_SILENT_GRAPH_SECS`, `ORCH_HEARTBEAT_SECS`, `ORCH_CI_TIMEOUT`,
  `ORCH_TIER` and `ORCH_TIER_MAX`; `--agent` and `--force-clean` set the matching variable.
- The holder drains the queue into its pool; `--max-parallel` (default 3) covers its own workers
  too. `--graph-plan` is never queued: it waits for the lock. `cdamux run drain
  [--repo R] [--max-parallel N]` takes the lock when it is free, claims by rename into
  `queue/claimed/<run>/`, requeues the claims of dead runs (not one whose worker is alive), runs the
  jobs and sends each job's `done` / `blocked` / `error` lines to its requester. Held lock: exit 75,
  the jobs stay. No detached waiter: the scheduler calls the drain, bounded by `ORCH_QUEUE_WAIT_SECS`
  (default 14 400 s; `ORCH_QUEUE_POLL_SECS`, `ORCH_QUEUE_WAIT_POLL` set the polls).
- A refused launch never consumes a job: when no agent could start (guard, missing board script,
  unresolved client, trust or boundary refusal, a child that cannot be spawned), the worker exits 78,
  the id stays unmarked and the job goes back to the queue; the holder does not retry it, and the
  requester gets an `error`. `run drain` (also `--job`) then exits 1, as does `--queue` when it
  drained its own job. A holder with its own work keeps its own exit code.
- Events: `lock {name: run}` and `queue {enqueue|claim|drop|drain}`. `cdamux proj locks [--json]` is
  their fold (holders, then queued and claimed jobs); `.orch/orch.lock*` and `.orch/queue/` are the
  cache, `cdamux proj rebuild` recreates the projection from the log alone.
- The merge lock (`.orch/merge.lock`) is separate: see [`merge.md`](merge.md).

## Steer

`cdamux task steer <task-id> <text>` appends `task.steer`. The loop consumes it only while an
implement or fix agent runs: the agent is stopped (`agent.exit` class `steered`) and relaunched
once, same tier, with the text under a `## Correction` section of the prompt. It is not an iteration.
A second steer stops the run with rc 4 (`steered twice; parent decides`). A steer that lands outside
a hop is dropped (`task.steer.ack`, `consumed_by: dropped`). The `.orch/run/<wid>.steer` file stays
a watched shim: it becomes one `task.steer` event and is removed (`<wid>` is the issue id, or
`pr-<N>` for `--mode pr-fix`).

## Blocked by

A direct `run --issue N` with an open `Blocked by:` issue starts no worker and exits 1, also when the
blocker or the repo cannot be read. Skipped for a foam slug, with `ORCH_FRONTIER=0` or without `gh`,
and for `--under-run` workers (the drain checks its jobs against the repo of the queue).

## Silence

One watchdog for the loop and the interactive `stuck` rule. Any of these resets the clock: a
`tool.call` event of the run, bytes in the agent log or pane, a file edited in the worktree. A heavy
slot wait pauses it. Verify is not watched.

## Events written

Every fact is appended to the log first (`cdamux log`, fail-open), then acted on; `runs/<id>.json`
and `cdamux proj tasks` are projections that `cdamux proj rebuild` recreates from the log alone.
See [`events.md`](events.md) for the payloads.

| Step | Events |
| ---- | ------ |
| Start | `run.start {mode: run, issues}`, `task.create {kind: issue, branch}` |
| Each hop | `agent.spawn`, `tool.call`*, `agent.exit {rc, class}` |
| Each verify | `lock {name: heavy}` (heavy command only), `verify.start`, `verify.end {rc, class, log_ref}` |
| Steer | `task.steer`, `task.steer.ack {steer, consumed_by}` |
| Progress and end | `task.update` (phase message, `status`, `pr`), `run.end {status: ok\|blocked}` |

\* only for clients whose adapter streams tool calls.

With `CDAMUX_AGENT_ID` set the run also sends its parent a `kind=report` heartbeat every
`ORCH_HEARTBEAT_SECS` naming the phase, and an end notice: `done`, or `error` for a blocked run.

## Dropped from the bash harness

`--sandbox` (exit 2), parallel `--graph-plan` tasks and the integrator agent, removing worktrees at
run end (kept unless `--force-clean`) and board reconcile at run start and end (ADR-033 decision 8).

## Tests

`crates/cdamux-cli/tests/run_cli.rs` walks the binary on a fixture repo (bare origin, stub agent,
stub `gh`): success with a fix hop and the open-PR step, failing verify (rc 4), host-lab (rc 5),
steer and second steer (rc 4), silent agent (rc 6), crashing agent (rc 4), stale merged PR, `--dry-run`; the ship pipeline stages are exercised there too
(the stub `gh` answers CI, files and merge from the bare origin).
Each failing case checks that the fold of the log equals the run caches. `run_queue_cli.rs` covers
rc 75, `--queue`, `--max-parallel` and `run drain`; `merge_cli.rs` adds the run + merge contention
acceptance (see [`merge.md`](merge.md#tests)); `pr_fix_cli.rs` covers `--mode pr-fix --pr`; `run_headless_cleanup_cli.rs` covers `--mode headless` and `run cleanup`; `run_flags_cli.rs` covers repeated `--issue`, `--fail-fast`, `--graph-plan` and `--sandbox`.
`parity_acceptance.rs` is the acceptance of epic #681: one board through frontier, queue, verifier,
review, CI, meta merge, reconcile, pr-fix, gate-batch and hand merge.

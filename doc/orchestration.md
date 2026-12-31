# Orchestration — how to run

Two ways to drive work: an interactive orchestrator session (`cdamux orch new`) and
one-shot runs (`cdamux run`). Reference pages, one per topic:

| Topic | Reference |
| ----- | --------- |
| `cdamux run`: flags, loop, review, pr-fix, queue, steer, watchdog, exit codes | [cdamux/docs/run.md](../cdamux/docs/run.md) |
| `cdamux merge`: allowlist, lock, rebase, exit codes, environment | [cdamux/docs/merge.md](../cdamux/docs/merge.md) |
| Event log, `cdamux log`, `cdamux task` graph | [cdamux/docs/events.md](../cdamux/docs/events.md) |
| Agents, inbox, state root | [cdamux/docs/architecture.md](../cdamux/docs/architecture.md) |
| Variables mapped to flags | [configuration.md](configuration.md#environment-variables) |

Host readiness (checks only, never installs):

```bash
./scripts/doctor.sh
```

Every command that launches a run agent needs `ORCH_GUARD=text` today (Claude only):
see [agents of a run](../cdamux/docs/run.md#agents-of-a-run).

## Interactive orchestrator (`cdamux orch new`)

```bash
cdamux orch new                              # project orchestrator, current repo
cdamux orch new --global                     # cross-project orchestrator
cdamux orch new --child --path /path/to/repo # project orchestrator under the global one
cdamux orch ls --json                        # every recorded orchestrator
```

It starts one long-lived session you chat with, following skill `cda-orchestrator`:
it never edits or verifies itself. Chat requests get one question round + GO, then a
planner worker (or fast-lane brief) before dispatch. Kanban issues go to
`cdamux run --queue`; research and small fixes go to interactive workers
(`cdamux worker spawn`), with results over `cdamux msg`. After dispatch it ends the
turn and waits for a nudge. It never spawns duplicates.

The boot prompt is delivered through `$CDAMUX_HOME/prompts/<host>.md` on the client
command line, as for workers, and the pane exports `CDA_ROLE=orchestrator` next to
`CDAMUX_AGENT_ID`. `--global` runs in `$CDAMUX_HOME/global` (`scope=global`; Fleet
**o** then **g**). `--child` needs a global caller and sets `parent` to it (ADR-015
depth ≤ 2); `--path` and `--child` are incompatible with `--global`. `cdamux capture`
prints a session's pane text read-only
([details](../cdamux/docs/architecture.md#read-only-inspection-388)).

## Runs

```bash
ORCH_GUARD=text cdamux run --repo /path/to/repo --issue 12 --issue 15
cdamux run --repo /path/to/repo --issue 12 --dry-run
ORCH_GUARD=text cdamux run --repo /path/to/repo --mode pr-fix --pr 88
```

A run needs `gh`, an agent CLI and a spec for each issue: a `foam/plans/PLAN-<id>-*`
file, a `## Agent Brief` comment by an `OWNER`/`MEMBER`/`COLLABORATOR`, or a `ready`
foam card with `## Acceptance` or `## Done when`. A foam-only slug needs no GitHub
issue. `cdamux task pick <id> --check` lists what is missing. Lanes:
[architecture.md](architecture.md#lanes).

Per issue: worktree from `origin/<default>` → implement → verify → fix → open the PR →
grounding verifier → review → CI → merge (ADR-016 meta PR only). A code PR ends
`in-review`: you merge it. Steps, exit codes and `--graph-plan`:
[run.md](../cdamux/docs/run.md#the-loop). Worktrees are kept; `--force-clean` removes
the one of a `done` run, `cdamux run cleanup` lists the leftovers.

### Client and tier

Each role (`worker`, `reviewer`, `verifier`, `pr-fix`) runs the CLI resolved as
`ORCH_AGENT_<ROLE>` > `--agent` / `ORCH_AGENT` > the parent session's CLI > first CLI
on `PATH` ([ADR-010](../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)).
`--dry-run` prints the client and the tier it picked.

Each role also runs at a **tier** (`small`, `medium`, `large`, `xxl`), turned into CLI
flags by [`config/tiers.tsv`](../skills/core/cda-dev/config/tiers.tsv), for example
`claude` at `large` is `opus --effort high`. Defaults and overrides:
[configuration.md](configuration.md#environment-variables).

The `claude` rows name **aliases**, so Claude Code picks the model version:

| Alias | Model | Claude Code |
|-------|-------|-------------|
| `opus` | Opus 5.6 (`claude-opus-5-6`) | 2.1.354 or later |
| `sonnet` | Sonnet 5.6 (`claude-sonnet-5-6`) | 2.1.354 or later |
| `fable` | Fable 5.2 (`claude-fable-5-2`) | 2.1.321 or later |

An older CLI resolves an alias to an earlier model: run `claude update`, or update
the package that provides `claude` (this repo does not pin it). In Claude apps
gateway sessions the gateway sets `opus` and `sonnet`, and `fable` is Fable 5.
`ANTHROPIC_DEFAULT_OPUS_MODEL`, `ANTHROPIC_DEFAULT_SONNET_MODEL` and
`ANTHROPIC_DEFAULT_FABLE_MODEL` override an alias. Source:
[Claude Code model configuration](https://code.claude.com/docs/en/model-config).

`cdamux run` warns (it does not refuse) when an alias resolved to another model than
this table. `--dry-run` asks with a one-turn `claude -p` started in `/` (it may cost
one small request), never from a worker or run agent session; a real run records
`resolved_model` on its `usage` event. Interactive spawns are not checked.

### Failures and steering

The loop never raises the tier ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)):
an infra failure stops at once, a failed verify or grounding check gets one retry, then
the parent decides (`cdamux tier decide`). To correct a live run, use
`cdamux task steer <task-id> <text>`, or write `<repo>/.orch/run/<worker-id>.steer`
(`pr-<n>.steer` for pr-fix; write a temp file and `mv` it). One steer per run:
[run.md](../cdamux/docs/run.md#steer). Silent agents:
[run.md](../cdamux/docs/run.md#silence).

### Heartbeats

With `CDAMUX_AGENT_ID` set (the parent), a run sends `kind=report` every
`ORCH_HEARTBEAT_SECS` (default 300) naming the phase, age and issues, then one `done`
or `error`. A `report` never wakes the parent on its own (ADR-018).

### pr-fix

Same-repo PRs only, with trusted feedback or red CI; it never merges. Refusals and
trust rules: [run.md](../cdamux/docs/run.md#pr-fix).

### Review gate

Small diffs outside the risk paths are `skipped`; the rest get an independent
reviewer and at most one fix hop. From the second round only data loss, a security
hole or an unmet acceptance criterion blocks, the rest becomes board cards, and the
reviewer may answer `simplify`:
[run.md](../cdamux/docs/run.md#review-gate).

## Verify levels

`cdamux verify` resolves and runs a repository's command; a run uses the same rules.

```bash
cdamux verify --print
cdamux verify --level slice --repo /path/to/repo
cdamux verify --level gate --trust untrusted
```

| Level | Runs | Declared as |
| ----- | ---- | ----------- |
| `slice` | every iteration | `verify-slice:` |
| `pr` | once `slice` is green, before the PR | `verify-pr:` |
| `gate` | before merge | `verify-gate:` |

A level reads its key in `AGENTS.md`, then `.cda/verify.toml` (`slice`, `pr`, `gate`
or the `verify-*` names). A level with no key uses the legacy command: the fenced block
under a `Verify` heading, then a `verify:` line, then repository heuristics
([ADR-006](../foam/decisions/ADR-006-review-gate-fail-closed-verify.md)). One level
never fills in for another. `ORCH_VERIFY` overrides every level. Under
`--trust untrusted` (pr-fix) only allowlisted commands run; a rejected level is skipped
when the legacy command is allowlisted.

**Verify is fail-closed.** With no command the run is `blocked`. The literal
`orch: allow-no-verify` in the issue body accepts `true` for that issue, only when the
author is `OWNER`/`MEMBER`/`COLLABORATOR`. A failure of the host lab (daemon, compose,
containers, lab up or down) blocks at once, without a fix hop.

The log is `--log`, by default under `$CDAMUX_HOME/verify/`. Each run appends
`verify.start` / `verify.end` to the event log.

**Heavy steps.** A `gate` verify, or a command with a line that is `heavy` or starts
with `heavy ` / `heavy:`, takes a host-wide slot under `$CDAMUX_HOME/heavy`
(`ORCH_HEAVY_SLOTS`, default 1; [ADR-026](../foam/decisions/ADR-026-heavy-verify-lock.md)).
A waiter shows phase `verify-wait`, which the silence watchdog does not count. A dead
holder's slot is freed.

## Merge

```bash
cdamux merge --repo /path/to/repo 58
cdamux merge --repo /path/to/repo 58 --allow-paths any
```

`cdamux merge` is the one command that writes the default branch: rebase merges only,
under `.orch/merge.lock`, ADR-016 allowlist by default, and always an `approved` or
`skipped` review verdict for the PR head. `cdamux run` records one; for any other PR:

```bash
cdamux run --mode review --repo /path/to/repo --pr 58
```

Its reviewer (Claude only) reads the PR and runs none of it; the command is refused to
workers. `--no-verdict "<reason>"` merges without a verdict (logged, refused to workers).
`--allow-paths any` is the maintainer's hand merge of a code PR. The maintainer runs
it, or names the PR and the cdamux orchestrator runs it (ADR-016 amendment
2026-12-07): never a worker, never a merge nobody ordered. Rules and exit codes:
[merge.md](../cdamux/docs/merge.md).

### Board reconcile

```bash
cdamux board reconcile --dry-run
cdamux board reconcile --pr
```

Moves `in-progress` / `in-review` cards whose PR merged to `done`; `cdamux merge` runs
`--pr` once after a merge (`ORCH_BOARD_RECONCILE=0` skips it). No flag only reports,
`--write` edits the work tree, `--pr` lands one commit through a `board/reconcile-*`
PR, merged when green, and closes the cards' issues. A PR whose checks are not green
stays open for the next run. A PR with no checks counts as green only with
`orch: allow-no-checks` or `ORCH_ALLOW_NO_CHECKS=1`, once `ORCH_CI_NO_CHECKS_GRACE`
(60 s) has passed without a check being reported.
The same commit archives finished plans: when every card a plan names is `done`, it
moves to `foam/archive/plans/`, its PRD to `foam/archive/prd/` with the last plan
naming it, and Markdown links follow (`--no-archive` skips this). Every mode also
lists as `unblocked` the `backlog` cards whose blockers are all done; a human moves
them to `ready`.

### PR watch

```bash
cdamux pr watch --repo /path/to/repo 58 --timeout 0
```

Prints one word: `green`, `red`, `none` (no checks), `timeout`, `merged` or `closed`.
Exit 0 for a green, mergeable PR or a merged one. No checks count as green only with
`ORCH_ALLOW_NO_CHECKS=1` or `orch: allow-no-checks` in `AGENTS.md`.

## Gate batch

```bash
cdamux run gate-batch --repo /path/to/repo 12 15 18
```

Merges those PR heads, in order, into `integration/<run id>` and runs `verify-gate`
once; on red it finds the failing PR. It never writes the default branch:
[run.md](../cdamux/docs/run.md#gate-batch). Merge the `pass` PRs in the printed order
with `cdamux merge`.

## Lock queue (exit 75)

One run per repo holds `.orch/orch.lock` (ADR-002). Without `--queue`, a held lock is
exit 75; with it, the job is queued for the holder.

```bash
ORCH_GUARD=text cdamux run --queue --repo /path/to/repo --issue 12
ORCH_GUARD=text cdamux run drain --repo /path/to/repo
cdamux proj locks
```

A job left when the holder releases waits for `cdamux run drain` (`--job <id>` waits
for one job). Job format, drain rules and events:
[run.md](../cdamux/docs/run.md#run-lock-and-queue-adr-032).

## Watch progress

```bash
cdamux proj progress
cdamux proj tasks
cdamux digest
ls "$CDAMUX_HOME/runs"
```

Worker phases come from the `tasks` projection; `runs/<run_id>.json` is its cache
(Fleet and API). `.orch/` in the target repo keeps logs and steer files only
([configuration.md](configuration.md#on-disk-state-under-the-target-repo)).

## Ready pickup (`cdamux run --watch`)

```bash
ORCH_AGENT=claude cdamux run --watch --once --dry-run --repo /path/to/repo
ORCH_AGENT=claude ORCH_GUARD=text cdamux run --watch --once --repo /path/to/repo
```

One tick, not a daemon (ADR-015): it lists the Ready cards of `foam/board/`, skips the
blocked, claimed or spec-less ones with a reason, claims up to `ORCH_MAX_PARALLEL`
(default 1) and drains the queue: [run.md](../cdamux/docs/run.md#frontier-and-watch).
It needs `--agent` or `ORCH_AGENT`: a timer has no parent session to inherit from.

### Systemd (opt-in)

Templates: `skills/core/cda-dev/templates/systemd/`. **Not** enabled by `install.sh`.

```bash
SKILL=~/.cursor/skills/cda-dev   # or the Claude / opencode skills dir
mkdir -p ~/.config/systemd/user
cp "$SKILL/templates/systemd/cda-watch."{service,timer} ~/.config/systemd/user/
cp "$SKILL/templates/systemd/cda-watch.env.example" ~/.config/cda-watch.env
# Edit ORCH_REPO, ORCH_AGENT (required) and PATH
systemctl --user daemon-reload
systemctl --user enable --now cda-watch.timer   # AFK ON
systemctl --user stop cda-watch.timer            # free this machine
```

Prefer a **dedicated host** (clone + `gh auth` + agent CLI) when the laptop should
stay free for interactive work.

## Headless (no Kanban)

```bash
ORCH_GUARD=text cdamux run --mode headless --repo /path/to/repo --prompt "fix the flaky auth test"
cdamux run --mode headless --prompt-file ./task.md --max-iter 5 --dry-run
```

One agent and a verify loop in the current tree: no issue, worktree or PR.

## Triage handoff

1. Groom with skill `cda-triage` until `ready-for-agent` + Status Ready + brief.
2. Run `cdamux run`, or enable the watch timer.
3. Review the PR; merge yourself.

## Migrating from the bash harness

The bash entry points are removed (#767). Replace them as follows; `ORCH_*` names are
unchanged unless [configuration.md](configuration.md#environment-variables) says so.

| Removed | Use |
| ------- | --- |
| `orch.sh --mode ready-pickup --issue N` | `cdamux run --issue N` |
| `orch.sh --mode pr-fix --pr N` | `cdamux run --mode pr-fix --pr N` |
| `orch.sh --mode drain` | `cdamux run drain` |
| `orch.sh --gate-batch …` | `cdamux run gate-batch …` |
| `orch.sh --max-parallel N` | `cdamux run --max-parallel N` |
| `orch.sh --max-iter N` | `ORCH_MAX_ITER=N` (the flag stays for `--mode headless`) |
| `orch-lock-retry.sh …` | `cdamux run --queue …` |
| `orch-auto.sh` | `cdamux run --watch` |
| `merge-lock.sh merge N` | `cdamux merge --repo R N --allow-paths any` |
| `merge-lock.sh -- CMD` | `cdamux merge --repo R -- CMD` |
| `headless.sh --prompt …` | `cdamux run --mode headless --prompt …` |
| `orch-cleanup.sh` | `cdamux run cleanup` |
| `cda-orch-auto.{service,timer}` | `cda-watch.{service,timer}` (disable the old timer first) |

Not carried over: `--sandbox` (refused), `--no-progress` and `--no-graph`, the
integrator agent, parallel `--graph-plan` tasks, workers in tmux sessions, removing
`done` worktrees at run end, board reconcile at run start and end. Merge messages still
start with `merge-lock:`.

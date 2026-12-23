---
name: cda-dev
description: >-
  Unified meta-orchestrator: intake, Ready pickup, or PR-fix through foam/kanban,
  git worktrees, verify loops, and CI-green PRs (ADR-016 meta auto-merge). Portable across
  Cursor, Claude Code, and opencode via `cdamux run` or skill-only fallback.
  Use for any feature or fix requested in chat (one subject or many), parallel
  features, or unblocking red CI.
---

# Dev orchestrator

If `CDAMUX_AGENT_ID` is unset, no orchestrator launched this session: the person in this chat is the parent, reply here, and send no `cdamux msg`. If it is set, that orchestrator is the parent: send `done` there, or `error` when blocked.

## Role

**Glue master** — orchestrates foam, Kanban, worktrees, workers, verify, and CI.
Never edits product application source; workers do. Holds ledger + ids + paths,
not full worker diffs.

| Phase | Owns | Delegates to |
| ----- | ---- | ------------ |
| Resolve / artifacts | Mode-dependent bootstrap | `cda-foam`, `cda-prd`, `cda-plan`, `cda-kanban` |
| Dispatch | Parallel workers in worktrees | [prompts/worker.md](prompts/worker.md), [prompts/reviewer.md](prompts/reviewer.md) |
| Verify loop | Local verify + review + CI watch | `cdamux run`, `cda-review`, project `AGENTS.md` |
| Aggregate | Ledger + human report | [templates/run-ledger.md](templates/run-ledger.md) |

Details: [conventions.md](conventions.md). Design:
[foam/archive/superpowers/2026-10-02-dev-orchestrator-design.md](../../../foam/archive/superpowers/2026-10-02-dev-orchestrator-design.md)
(historical; operator truth in `doc/orchestration.md`).

## Modes

| Mode | Trigger | Human GO | Bootstrap | Exit |
| ---- | ------- | -------- | --------- | ---- |
| `intake` | Feature/fix request in chat, one or more subjects | Yes (breakdown) | N≥1 Ready cards with `## Acceptance`; 2+ children: also epic issue + approved PRD + plan | PRs CI-green |
| `ready-pickup` | Ready `foam/board` cards | No | Plan **or** agent brief / card with `## Acceptance` or `## Done when` (fast-lane) | PRs CI-green |
| `pr-fix` | PR URL/number | No | None | Same PR CI-green, trusted review feedback addressed (none + green → no agent) |

Single-PR work: a `foam/board` card with `## Goal` and `## Acceptance` (or
`## Done when`) is the contract; PRD + plan only for multi-PR work or an
architecture decision.

**Lanes (ready-pickup):** if `foam/plans/PLAN-<id>-*` exists, or the `ready` card
links a plan (`[[../plans/PLAN-<epic#>-slug]]`, how a child gets its epic plan) →
`full` (plan/PRD). Else → `fast`; the brief is, in order, the trusted `## Agent Brief` comment (numeric
ids only), then the `foam/board` card itself when it is `ready` and has that contract
section (read from the worker worktree, so only merged text counts; a slug never calls
`gh issue`). Otherwise `blocked`. See foam ADR-002.

Intake Q&A: [prompts/intake.md](prompts/intake.md) — questioning policy is
`cda-grill`: **one** frontier round (every question whose answer changes the
breakdown, each with a recommended answer; "ok" accepts them all), then GO.
PR repair: [prompts/pr-fix.md](prompts/pr-fix.md) — same-repo PRs only; a fork PR or a
head on the default branch is `blocked` before any agent run. Fast-lane briefs,
`orch: allow-no-verify` and pr-fix review feedback count only from
`OWNER`/`MEMBER`/`COLLABORATOR` authors.
Epic table: [templates/epic-breakdown.md](templates/epic-breakdown.md).

## Hard rules

1. Master **never** edits product application source; workers do.
2. One child = one worktree = one branch = one PR.
3. Autonomy stops at **CI green + mergeable PR**, except ADR-016 allowlist
   self-merge after the review gate.
4. **Merge only when the ADR-016 predicate is true**: every path in the
   GitHub PR (`gh pr diff --name-only`, including rename-from) **and** the
   worktree `git diff --name-only --no-renames` merge-base…HEAD is
   `foam/board/**`, `prd/`, `plans/`, `foam/decisions/`, or other foam that
   does not change product status (`foam/out-of-scope.md` and `foam/features/**` fail closed). Then
   **`cdamux run`** merges (`gh pr merge --rebase --match-head-commit`) after verify +
   independent review (verdict file = `approved`) + checks
   green-or-none, under the per-repo merge lock, after fetching the default
   branch (rebase + re-verify when behind; `mergeable=UNKNOWN` refused; a repo
   without rebase merges or a failed merge is an `error`).
   Workers never merge themselves (ADR-006: writer self-review is not the
   gate). Any other path → leave the PR open: the maintainer merges it, or
   names the PR and the cdamux orchestrator runs
   `cdamux merge --repo <repo> --allow-paths any <N>` (ADR-016 amendment
   2026-12-07; it rebases a clean behind PR itself, refuses a conflict). Never a worker spawned to merge, never a merge nobody ordered.
   Never force-push to main/master.
5. Harness uses `cdamux` / `git` / `gh` only — no proprietary IDE APIs.
6. Do **not** invent product decisions to unblock; surface **BLOCKED**.
7. A failure keeps the tier ([ADR-024](../../../foam/decisions/ADR-024-failure-class-and-tiers.md)).
   Infra stops. A product failure retries once at the same tier and model
   (effort one step up), then the run is **BLOCKED**. The parent names the next tier (Escalation, below).
8. The reviewer runs at `large` at least and the verifier never below the
   writer's tier; planner and research start at `large`.

Intake-only: no issues, PRD, plans, branches, or code before user **GO** on the
epic breakdown. English for GitHub / foam artifacts; match user language in chat.

## Escalation

Whoever launches the run is the parent (ADR-024 §7). The writer starts at `large`
for a bug with no reproducer; concurrency, locking, sandbox, permission or
security code; a change across crates or to the event log or state model;
fast-lane work with no command to check it. Else `medium`.

After a `quality` stop, classify it: `spec` or `effort` → fresh run at the same
tier; `capability` → one rung up, once; a failure at `large` → ask the maintainer
(`xxl` only on their word). Record it first with `cdamux tier decide`; exit 1 =
no run. Full decision table: `cda-orchestrator` § Escalation.

## Pipeline

```
Resolve context (repo, foam, board, agent CLI)
  → Create missing artifacts (GO gate for intake): child cards with `## Acceptance`; 2+ children: epic issue + `foam/prd/PRD-<epic>-*.md` + `foam/plans/PLAN-<epic>-*.md`
  → Frontier gating (hold children with an open `Blocked by:` issue)
  → Ownership check (non-overlapping paths when parallel)
  → Provision worktrees under .orch/worktrees/
  → Dispatch workers (job pool, cap ORCH_MAX_PARALLEL, default 3, queue overflow)
  → Live graph in `$CDAMUX_HOME/runs/<run_id>.json` (skill `cda-graph`; cdamux Orch graph tab)
  → Per worker: graph nodes implement → verify → (optional) fix → grounding verifier
  → Per worker: systematic review → open/update PR
  → CI loop (gh pr checks) until green or BLOCKED
  → ADR-016 allowlist → `gh pr merge`; else report mergeable PR (do not merge)
```

Verify oracle (order): project commands from `AGENTS.md` (host/Mise first;
`nix develop` last resort per **nix-develop-shell**) → systematic review
(critical/important fixed or BLOCKED) → remote CI green.
Graph motion budget: one same-tier quality retry, then **BLOCKED** for the parent
(ADR-024). `ORCH_MAX_ITER` (default 10) is only a ceiling: the loop stops after one quality retry anyway. It does not raise the model.
The foam-grounded verifier agent is on by default; `ORCH_GRAPH_VERIFY=0` disables it.

### Optional design loop (`CDA_DESIGN_LOOP`)

Default: workers do **not** run `cda-design-loop`.
Opt-in when UI files change and a project brief exists, if any of:

- env `CDA_DESIGN_LOOP=1`
- `--design-loop` on orch / dispatch (when wired)
- `AGENTS.md` Project-specific notes contains `design-loop: auto`

UI path heuristic: `*.vue`, `*.tsx`, `*.jsx`, `*.css`, `*.scss`, or paths under `pages/`, `app/`, `components/`, `layouts/`.

## When to use the harness

Prefer `cdamux run` when `cdamux` and a supported agent CLI are on `PATH` (Cursor agent,
`claude`, `opencode`, `codex`, or `ORCH_AGENT` / `--agent` override).
A cdamux orchestrator (`CDA_ROLE=orchestrator`) starts it in the background and
ends the turn. That pane does not watch the run.

Workers inherit the CLI of this session (ADR-010). Set nothing unless the user asks
for another CLI; then put the request on the `cdamux run` command line:
"worker en codex" → `--agent codex`, "verifier en codex" →
`ORCH_AGENT_VERIFIER=codex`, "tout en cursor" → `ORCH_AGENT=agent`. Role variables:
`ORCH_AGENT_WORKER`, `ORCH_AGENT_REVIEWER`, `ORCH_AGENT_VERIFIER`, `ORCH_AGENT_PR_FIX`.
`--mode pr-fix` resolves like any run: `--agent`, `ORCH_AGENT_PR_FIX`, `ORCH_AGENT`, this
session's CLI, `PATH`.
Set `ORCH_GUARD=text` on every run that launches an agent (issue, pr-fix, headless, watch): run
agents cannot use the default sandbox guard yet. It covers Claude only; another CLI (the `codex`
examples above) needs `ORCH_UNGUARDED=1`, which runs it with no boundary: ask the user first.
Check the worker client with `--dry-run` (`client: <cli> (<source>)`).

```bash
ORCH_GUARD=text cdamux run --issue 12 --issue 15
ORCH_GUARD=text cdamux run --mode pr-fix --pr 88 --agent claude
cdamux run --issue 12 --dry-run
ORCH_GUARD=text cdamux run --issue 42 --graph-plan foam/plans/graph/issue-42.json
bash ~/.cursor/skills/cda-graph/scripts/graph-plan-validate.sh foam/plans/graph/issue-42.json
ORCH_GUARD=text ORCH_GRAPH_VERIFY=0 cdamux run --issue 12
cdamux run gate-batch --repo "$REPO" 12 15 18
```

`cdamux run gate-batch` merges those PR heads into
`integration/<ORCH_RUN_ID>` and runs `verify-gate` once. Stdout is
`verdict PR #<n> pass|fail|unknown`. A content conflict prints
`conflict: PR #<a> #<b>` and stops. It does not merge PRs into the default
branch; `pass` verdicts stay on the ADR-016 / owner merge path, in that order.
Ready-pickup still runs `verify-gate` once per issue.

Graph cookbook: [doc/graph-orchestration.md](../../../doc/graph-orchestration.md) and skill `cda-graph`.

### AFK auto (Ready poller)

Opt-in poller: discover Ready cards and run `ready-pickup` (not headless):

```bash
ORCH_AGENT=claude cdamux run --watch --once --repo /path/to/repo --dry-run
ORCH_GUARD=text ORCH_AGENT=claude cdamux run --watch --once --repo /path/to/repo
```

Systemd user templates: `templates/systemd/` — copy, set `ORCH_REPO`,
`ORCH_AGENT` (required: no parent session to inherit from) and keep `ORCH_GUARD=text`, then
`systemctl --user enable --now cda-orch-auto.timer` (stop the timer to free the
machine). Prefer a dedicated host for AFK load. Units are **not** enabled by
`install.sh`.

### Headless one-task (no Kanban / worktree)

For a single prompt + verify loop against the current repo (no issue/PR):

```bash
cdamux run --mode headless --agent claude --prompt "fix the flaky auth test" --dry-run
ORCH_GUARD=text cdamux run --mode headless --agent claude --prompt-file ./task.md --max-iter 5
```

Host readiness (does not install packages): `./scripts/doctor.sh` from the kit root.

`cdamux proj progress` prints the phase of each open task.

`--sandbox` is refused (exit 2): put the client's own sandbox flags in `--agent`.

## Skill-only fallback

If the harness is missing, unusable, or no agent CLI is available, follow
`cda-graph` § Cursor session fallback for the full procedure (worktrees,
workers, verify, CI watch, graph nodes). A cdamux orchestrator does not run
that fallback in its pane. Hard rules still apply: same prompts
and ledger template; master never edits product source; no merge except
ADR-016 allowlist after the review gate; no invented product decisions.

## Worker contract (master injects)

Mode + issue#/PR#; plan path; epic PRD + ADRs; worktree path + branch; verify
hints; max-iterations. Workers must not touch other worktrees,
skip verify, expand scope beyond approved plan/PRD, or invent product
decisions. They must not merge (spawned workers included). `cdamux run` merges
after independent review + checks when the ADR-016 predicate is true.

**BLOCKED:** ADR conflict, product ambiguity, missing secrets/access, ownership
collision, max iterations, CI red needing product/decision input.

## Integration

| Skill | Role |
| ----- | ---- |
| `cda-foam` | ADRs, index, post-merge import |
| `cda-prd` | Epic PRD (`intake`) |
| `cda-plan` | Epic plan, one slice per child (`intake`, 2+ children) |
| `cda-kanban` | Issues, board, claim protocol |
| `cda-commit` | Conventional Commits on worker branches |
| `cda-review` | Systematic review before / with PR |
| `cda-graph` | Graph orchestration model, foam export, OpenClaw mapping |
| `cda-doc-hygiene` | Layout verify; archive closed plans before long-running orch |
| Host plugins | Compose `loop-on-ci`, Bugbot, security review — do not replace |

## Out of scope (v1)

- Auto-merge of product / `doc/` / skills diffs (ADR-016 allowlist is in scope)
- Full per-worktree runtime isolation (DB/Docker) — warn only; see design spec
- ADK eval harness, UI dashboard, Windows sandbox

## Links

| Resource | Path |
| -------- | ---- |
| Operator docs | [doc/orchestration.md](../../../doc/orchestration.md), [doc/architecture.md](../../../doc/architecture.md) |
| Conventions | [conventions.md](conventions.md) |
| Intake / worker / reviewer / pr-fix | [prompts/](prompts/) |
| Ledger | [templates/run-ledger.md](templates/run-ledger.md) |
| Harness | [cdamux/docs/run.md](../../../cdamux/docs/run.md), [cdamux/docs/merge.md](../../../cdamux/docs/merge.md). The old bash entry points (`scripts/orch.sh` and the others) are shims over `cdamux`, kept for one release |
| Systemd templates | [templates/systemd/](templates/systemd/) |
| ADR-002 | [foam/decisions/ADR-002-orch-auto-and-fast-lane.md](../../../foam/decisions/ADR-002-orch-auto-and-fast-lane.md) |

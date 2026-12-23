# Configuration

## Host CLIs

| Tool | Used by |
| ---- | ------- |
| Agent CLI (`agent`, `cursor-agent`, `grok`, `claude`, `opencode`, `codex`, `agy`) | `orch.sh`, `headless.sh` |
| `gh`, `git` | Kanban / CI modes of orch |
| `jq`, `flock` (optional: mkdir lock fallback) | `orch-auto.sh`, `orch.sh`, `orch-lock-retry.sh` (ready-pickup / pr-fix) |
| `bwrap` (required for `--sandbox`) | `--sandbox` exits if missing (no unsandboxed fallback) |
| Optional `mise` | Pins Node/Rust from root `mise.toml` (ADR-013); not required |

See [`docs/recommended.md`](../docs/recommended.md). The kit never installs
these (`./scripts/doctor.sh` only checks `PATH`). With a Cursor CLI present it also runs
`--list-models` once and warns for each `cursor` model id of the active tier table
(`ORCH_TIERS_FILE` or the kit default) that is not listed; warning only, exit status unchanged.

## Optional Mise toolchain (Node / Rust)

Root [`mise.toml`](../mise.toml) (+ [`mise.lock`](../mise.lock)) may pin Node and
Rust to match the flake `devShell` (today: Node 24.15.x, Rust 1.95). Stance:
**Mise alongside Nix** — keep flake packages, modules, and `devShells.default`
([ADR-013](../foam/decisions/ADR-013-mise-alongside-nix-devshell.md)).

Verify ladder (same as `AGENTS.md`; **default: no `nix develop`**):

1. Host PATH when Node/Rust/jq/… are already correct.
2. Else one outer Mise: `mise install` once, then `mise activate` (preferred) or
   `mise run verify` / `mise exec -- bash scripts/verify.sh`. **Do not** use
   Mise shims as the primary agent PATH.
3. Else (toolchain still missing) **one** `nix develop -c bash scripts/verify.sh`
   — never wrap every subcommand (skill **nix-develop-shell**, ADR-013).

`scripts/verify.sh` stays Nix- and Mise-agnostic; Mise only supplies PATH when
you wrap or activate. On NixOS, enable **nix-ld** so Mise can use prebuilt Node
binaries (`all_compile = false` in `mise.toml`).

## Worktree trust

`orch.sh` and `cdamux worker spawn` check trust before they start an agent in a
worktree, and refuse with one line naming what to add
([ADR-013](../foam/decisions/ADR-013-mise-alongside-nix-devshell.md) rule 6).

| Check | When | Passes when |
| ----- | ---- | ----------- |
| mise | repo and worktree have `mise.toml`, `mise` on PATH | in both, `mise trust --show` reports a trusted config and no untrusted one |
| direnv | repo and worktree have `.envrc`, `direnv` on PATH | in both, `direnv status` reports the found `.envrc` as allowed |
| Claude folder | Claude agents | the worktree, or its source repo, has `hasTrustDialogAccepted: true` |

The check never grants mise or direnv trust. Claude folder trust is **copied** from
the source repo's entry to its new worktree in the active Claude config
(`$CLAUDE_CONFIG_DIR/.claude.json`, else `~/.claude.json`; the account's config dir
with `--account`). Only a git worktree of that repo under `<repo>/.orch/worktrees`,
`[worktrees].root` or `$CDAMUX_HOME/worktrees` gets it. The entry must name the repo
itself: trust on a parent directory is not read. `orch.sh` writes nothing itself: it
runs `cdamux worker trust --repo <repo> <worktree>`, and refuses when no `cdamux`
with that command is on PATH. `cdamux worker spawn --here` applies the same checks
to the checkout itself.

Trust the repo once: run `claude` in it and accept the dialog. `orch.sh --sandbox`
runs skip these checks (the sandbox sees neither the repo's `.git` nor your home).

### mise and direnv: `cda.aitools.trust`

Opt-in, off by default, needs `deploy.enable`:

```nix
cda.aitools.trust = {
  enable = true;
  extraRoots = ["/path/to/other-projects"]; # besides cdamux.projectsRoot
};
```

It writes the two files below, listing `cdamux.projectsRoot`, `extraRoots` and
`$CDAMUX_HOME/worktrees` (from `cdamux.home`, else
`~/.local/state/cdamux/worktrees`). **Everything under those paths is trusted**, so
list only directories whose repos you own. Both files are managed whole: move any
existing content into your Nix config first. NixOS `programs.direnv` sets
`DIRENV_CONFIG=/etc/direnv`, so direnv ignores `~/.config/direnv`: when
`programs.direnv.enable` is true, the module also appends the same prefixes to
`programs.direnv.settings.whitelist.prefix` (a list, so it merges with your own
entries). Hosts without that option (nix-darwin) only get the user file. The
preflight refusal names the effective file (`$DIRENV_CONFIG/direnv.toml`, else
`~/.config/direnv/direnv.toml`).

Without Nix, the same by hand:

```toml
# ~/.config/mise/conf.d/cda-trusted.toml
[settings]
trusted_config_paths = ["/path/to/projects", "~/.local/state/cdamux/worktrees"]
```

```toml
# ~/.config/direnv/direnv.toml
[whitelist]
prefix = ["/path/to/projects/", "~/.local/state/cdamux/worktrees/"]
```

Keep the trailing `/`: direnv matches a prefix as a string, so `/path/to/projects`
would also allow `/path/to/projects-other`.

## Environment variables

| Variable | Default | Meaning |
| -------- | ------- | ------- |
| `ORCH_AGENT` | inherited | Agent CLI for every role. Unset → CLI of the session that launched `orch.sh` (`CLAUDECODE`, `CODEX_THREAD_ID`/`CODEX_SESSION_ID`, `CURSOR_INVOKED_AS`, else `ps` ancestry including `agy` / `grok`), then first of `claude`, `agent`, `cursor-agent`, `grok`, `opencode`, `agy` on `PATH` ([ADR-010](../foam/decisions/ADR-010-worker-cli-inheritance-and-tiers.md)). **Required** by `orch-auto.sh` (exit 2 when empty) |
| `ORCH_AGENT_<ROLE>` | unset | Per-role CLI, beats `ORCH_AGENT`: `ORCH_AGENT_WORKER`, `ORCH_AGENT_REVIEWER`, `ORCH_AGENT_VERIFIER`, `ORCH_AGENT_INTEGRATOR`, `ORCH_AGENT_PR_FIX` |
| `ORCH_GROK_BG_WAIT` | `3600` | Seconds passed as `--background-wait-timeout` when the CLI basename is `grok`. Grok's own default (600) exits the worker while a long background verify is still running. A non-numeric value falls back to 3600. Other CLIs do not get the flag. Heavy-lock queue time is not part of this timeout: the orchestrator waits after the CLI returns |
| `ORCH_TIER_<ROLE>` | `medium` (`small` for `integrator`; `large` for `reviewer`, `planner`, `research`; the writer's tier for `verifier`) | Per-role tier (`small`, `medium`, `large`, `xxl`): `ORCH_TIER_WORKER`, `ORCH_TIER_REVIEWER`, `ORCH_TIER_VERIFIER`, `ORCH_TIER_INTEGRATOR`, `ORCH_TIER_PR_FIX`, `ORCH_TIER_PLANNER`, `ORCH_TIER_RESEARCH`. A tier maps to model/effort flags per CLI in [`config/tiers.tsv`](../skills/core/cda-dev/config/tiers.tsv). An agent command that already passes `--model` / `-m` is `pinned` and gets no tier flags. The reviewer is never below `large`, the verifier never below the writer's tier ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)) |
| `ORCH_TIER` | unset | Tier chosen by the parent for this run. Beats `ORCH_TIER_<ROLE>`, except for `reviewer` (ignores it) and `verifier` (takes it as its floor). A graph-plan task `tier` sets it as the start tier. The worker loop does not change it ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)) |
| _(cdamux)_ `cdamux tier resolve --command <cmd> [--role <role>] [--tier <t>] [--tier-<role> <t>]` | — | Prints `<tier><TAB><flags>` exactly as `orch_agent_tier` (`pinned` for a `--model` / `-m` command). Precedence: `--tier` > `ORCH_TIER` > `--tier-<role>` > `ORCH_TIER_<ROLE>` > default (`reviewer` and `verifier`: see `ORCH_TIER_<ROLE>`). Roles with a flag: `worker`, `reviewer`, `verifier`, `integrator`, `pr-fix`, `planner`, `research`. Exit 1: tier table not readable ([PLAN-679](../foam/archive/plans/PLAN-679-cdamux-run-core.md) slice 2) |
| _(cdamux)_ `cdamux tier decide <repo>#<id> --failed <tier> --class spec\|effort\|capability` | — | Parent only, after a `quality` stop: records the reason class (`tier.decide`, listed by `cdamux digest` for a day) and prints the tier of the fresh rerun; `capability` goes one rung up. Exit 1 (nothing recorded): failed at `large` or above, or already raised once; ask the maintainer ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md) §7) |
| `ORCH_TIER_MAX` | `large` | Highest tier `orch_tier_escalate` will export (`small`, `medium`, `large`, `xxl`; anything else → `orch.sh` exits 2). It is a ceiling for a parent script only: the worker loop never calls `orch_tier_escalate` and never raises the tier on its own ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)). It does not limit `ORCH_TIER`, `ORCH_TIER_<ROLE>` or `worker spawn --tier`. `xxl` stays opt-in |
| `ORCH_TIERS_FILE` | kit `config/tiers.tsv` | Replaces the whole tier table (`cli<TAB>tier<TAB>flags`, `#` comments; `cursor` rows serve `agent`, `cursor-agent` and `grok`). Missing / unreadable file → `orch.sh` exits 2. A CLI with no row runs without flags and warns once per run |
| `ORCH_REVIEW_MIN_LINES` | `50` | _(cdamux run, `run_review.rs`)_ An independent reviewer runs when the diff changes more lines than this; a smaller diff with no risk path gets a `review.verdict` event `skipped` with its class as `reason` ([ADR-033](../foam/decisions/ADR-033-cdamux-run-parity-shim.md) decision 2). The review is a `task.create kind=review` child of the issue task; each verdict carries the PR head `sha` it judged, and a verdict for another sha is stale and counts as missing (`error`, blocked, no fix hop). One fix hop, then `blocked: review: changes_requested` |
| `ORCH_REVIEW_RISK_PATHS` | `cdamux/crates,scripts,.github,hooks` | Comma-separated directories: a diff touching one (as a leading or inner directory, so `scripts` covers skill scripts) is reviewed whatever its size |
| `ORCH_ROLE` | `worker` | Internal: role of the current agent call, set by the harness at each call site (`pr-fix` loop runs with `ORCH_ROLE=pr-fix`) |
| `ORCH_MAX_PARALLEL` | `3` (`1` for `run --watch` / orch-auto) | Workers the lock holder runs at once, own and queued together (`--max-parallel` wins) |
| `ORCH_MAX_ITER` | `10` | Ceiling on implement/fix attempts per worker. The loop stops after one same-tier quality retry, effort one step up (two attempts) and at once on an infra failure, so values above `2` change nothing and `1` disables the retry. A steer continuation does not use an attempt ([ADR-024](../foam/decisions/ADR-024-failure-class-and-tiers.md)) |
| `ORCH_HEAVY_SLOTS` | `1` | How many heavy verifies run at once on this host, across repos. Heavy means role `gate`, or a command with a line that is `heavy` or starts with `heavy ` / `heavy:`. Slots live in `$CDAMUX_HOME/heavy`. `0`, a leading zero, or a non-numeric value falls back to 1. A waiter publishes phase `verify-wait`. A dead pid frees the slot ([ADR-026](../foam/decisions/ADR-026-heavy-verify-lock.md)) |
| `ORCH_SILENT_GRAPH_SECS` | `900` | While `graph implement` or `graph fix` runs, no new bytes in the worker log (`.orch/run/<worker>.log`) or the tmux pane for this many seconds sends one parent `kind=report`, marks the issue `blocked`, and does not start another fix hop ([ADR-020](../foam/decisions/ADR-020-orch-run-liveness.md)). Growth resets the clock. Seconds with that worker's phase `verify-wait` do not count. Verify and CI are not watched. Not the [ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) reminder for a worker that is already `blocked` |
| `ORCH_HEARTBEAT_SECS` | `300` | Print-mode `orch.sh` with `CDAMUX_AGENT_ID` set sends one parent `kind=report` this often: `phase`, `age`, and `issues` ([ADR-020](../foam/decisions/ADR-020-orch-run-liveness.md)). The first tick waits one interval. No parent id sends nothing |
| `ORCH_QUEUE_WAIT_SECS` | `14400` | Drain waiter of a queued job (`orch-lock-retry.sh`, PLAN-549; `cdamux run drain --job`, and the wait of `cdamux run --queue` when a job cannot be written): after this long with no live lock holder (`.orch/queue/holder.pid`) and no live worker on the job, the requester gets one `kind=error`; the job stays queued. Time with a live holder or worker does not count ([orchestration](orchestration.md#lock-queue-exit-75)) |
| `ORCH_QUEUE_WAIT_POLL` | `2` | Seconds between drain-waiter checks |
| `ORCH_QUEUE_POLL_SECS` | `1` | Seconds between queue checks while a lock holder drains its pool |
| `ORCH_PROGRESS` | `auto` | Set `0` to disable TTY dashboard |
| `ORCH_SANDBOX` | off | `1` / `--sandbox` → bubblewrap required |
| `ORCH_TMUX` | `1` | `1` → each worker's agent runs in a detached tmux session `orch-<run>-<worker>` (`@cdamux_*` options, log `.orch/run/<worker>.log`); set `0` for headless tests; ignored with `--sandbox` (the tmux server runs outside bwrap); see [ADR-007](../foam/decisions/ADR-007-cdamux-session-hierarchy.md) / [ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) |
| `ORCH_TMUX_KEEP` | `0` | `1` → keep the worker session after the agent exits (state `done` / `error`) |
| `ORCH_ALLOW_NO_CHECKS` | `0` | `1` → empty PR checks count as green. Without it, empty checks fail-fast as `none` (no CI wait). Also enabled by `orch: allow-no-checks` in `AGENTS.md`. |
| `ORCH_CI_TIMEOUT` | `1800` | Seconds to wait for PR checks; still pending at the deadline → `CI timeout` (reported apart from a red check) |
| `ORCH_MERGEABLE_WAIT` | `60` | Seconds to re-ask GitHub while `mergeable` is `UNKNOWN`; still `UNKNOWN` → not mergeable |
| `ORCH_MERGE_LOCK_WAIT` | `ORCH_CI_TIMEOUT` + 900 | Seconds an ADR-016 merge waits for `.orch/merge.lock` (one merge at a time per repo) before failing; also used by `scripts/merge-lock.sh` |
| `ORCH_MERGE_REBASE_VERIFY` | unset | `scripts/merge-lock.sh merge` light verify after it rebases a behind PR: a command run in the temp worktree; `none` / `0` = skip; unset = the repo's verify-slice, and a docs-only diff skips it. A meta merge (ADR-016) of a repo that declares `verify-gate` or `verify:` runs that command instead, docs or not |
| `ORCH_MERGE_REBASE_WAIT` | `60` | Seconds `merge-lock.sh merge` waits for GitHub to show the rebased head before refusing |
| `ORCH_COPY_ENV` | `0` | `1` → copy `.env` into worktrees |
| `ORCH_VERIFY` | unset | Override verify command for every role (`worker`, `pr`, `gate`). Allowlisted under pr-fix. A level the allowlist rejects falls through to an allowlisted legacy command (`bash scripts/check.sh`, `bash scripts/verify.sh`). A `heavy` / `heavy:` prefix is not part of that check: an allowlisted command keeps its marker |
| `ORCH_FRONTIER` | `auto` | `0` disables Blocked-by gating |
| `ORCH_FORCE_CLEAN` | off | Remove worktrees after success |
| `ORCH_BOARD_RECONCILE` | `1` | After `cdamux merge` (or the `merge-lock.sh merge` shim, or a run's ADR-016 meta merge) releases the lock, one `cdamux board reconcile --pr` moves cards whose PR merged to `done` via a foam-only self-merged PR; `0` = off. A run does not reconcile at its start or end ([ADR-016](../foam/decisions/ADR-016-foam-first-kanban.md) §3b) |
| `ORCH_MIN_FREE_GIB` | `40` | Refuse to create a worktree below this free space (plus the checkout size) on `.orch/`'s filesystem, or when `df` fails; `0` = off. At the end of a run orch.sh frees build dirs of finished `.orch/worktrees` with `cdamux worker clean` when cdamux is on PATH ([ADR-017](../foam/decisions/ADR-017-worktree-build-cache-cleanup.md)) |
| `ORCH_REPO` | cwd / `--repo` | Target git tree (required in systemd env) |
| `ORCH_FOAM_BOARD` | discovered | Path to `foam-board.sh` for orch-auto Ready listing |
| `ORCH_GH_BOARD` | discovered | Legacy alias for `ORCH_FOAM_BOARD` |
| `CDA_DESIGN_LOOP` | off | Opt-in design loop for UI diffs |
| `ORCH_GRAPH` | `1` | Live `$CDAMUX_HOME/runs/<run_id>.json` via `cdamux state` (`0` / `--no-graph` off; the worker loop and verifier still run) |
| `ORCH_GRAPH_VERIFY` | `1` | foam/plan verifier agent after local verify; `0` disables |
| `ORCH_GRAPH_INTEGRATOR` | `auto` | Integrator after workers (`1` always, `0` never) |
| `ORCH_GRAPH_PLAN_PARALLEL` | `auto` | Graph-plan tasks: `auto` / `parallel` / `sequential` |
| `ORCH_GRAPH_PLAN_MAX_PARALLEL` | `$ORCH_MAX_PARALLEL` | Parallel cap for `--graph-plan` tasks |
| `CDA_GRAPHIFY` | unset | `1` when `cda.aitools.graphify.enable` → kit skills and the kiss SessionStart hook prefer `graphify-out/` before grep/file reads ([ADR-008](../foam/decisions/ADR-008-graphify-code-graph.md); never set by `install.sh`) |
| `KISS_MAP` | graphify pointer only | `1` → also inject the repo map at SessionStart (off by default: SessionStart stays under 1 KB); `0` → skip all SessionStart orientation |
| `CDA_ROUTING` | on | `0` → skip the SessionStart lane-routing block (feature/fix → `cda-dev`); also silent when `ORCH_RUN_ID` is set, or when the project dir is under a path prefix listed in `$CLAUDE_CONFIG_DIR/cda-routing-off` (one per line, `#` comments; for directories another workflow routes) |
| `CDA_ROLE` | unset | `orchestrator` → SessionStart injects the orchestrator routing block (`ORCH_ROUTING` in `cdamux/crates/cda-hook/src/kiss.rs`) instead of the default lane text; set by cdamux on orchestrator panes ([PRD-356](../foam/prd/PRD-356-orchestrator-actually-orchestrates.md)) |
| `CDA_FOAM_HOME` | unset | Shared foam home (`cda.aitools.foamHome`); `cda-floorplan` writes `$CDA_FOAM_HOME/projects/<repo>/floorplan/` when the project has no `foam/` |
| `FLOORPLAN_ENGINE` / `FLOORPLAN_AGENT` | auto | Override Ask / build agent for `cda-floorplan` (`agent`, `cursor-agent`, `grok`, `claude`, `opencode`, `codex`) |
| `CDA_AITOOLS_HOME` | `~/.config/cda-aitools` | Companion config root (`cda.aitools.configRoot` or env) |
| `CDAMUX_HOME` | `${XDG_STATE_HOME:-~/.local/state}/cdamux` | cdamux state root (`agents/`, `runs/`, restore registry, …). Set `cda.aitools.cdamux.home` to export it from the Nix module (shells, systemd/launchd, spawned panes — #391). [ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) |
| `CDAMUX_CONFIG` | `${XDG_CONFIG_HOME:-~/.config}/cdamux/config.toml` | Override path to the cdamux TOML config file |
| `CDAMUX_AGENT_ID` | unset (set by cdamux at spawn) | Stable agent id (`a-xxxxx`) exported into the agent process / pane env |
| `CDA_ROLE` | unset (set by cdamux for orchestrator panes) | `orchestrator` on orchestrator spawn/respawn pane commands only; workers and plain agents leave it unset (hook signal; role of record stays in agent state — [ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md)) |

Harness unit tests (`skills/core/cda-dev/scripts/tests/helpers.sh`) export a temp
`CDAMUX_HOME` and unset `CDAMUX_AGENT_ID` so `verify` never writes live state or the
live orchestrator inbox (#361).

### cdamux state and inbox

Hooks, orch and workers write agent/run JSON only through `cdamux state set|get|append`
under `$CDAMUX_HOME` (format private). Hard cut (#252): `orch.sh` / `graph-node.sh`
write runs and one Agent per worker there when `cdamux` is on `PATH`; missing binary →
silent no-op (no in-repo `.orch/graph` / `status.json`). Fleet and `/v1/orch-*` read
`$CDAMUX_HOME/runs/` (+ agents). With `$CDAMUX_AGENT_ID` set, the orch run records that
agent as `parent` (sub-run). Under a parent, `orch.sh` also sends `cdamux msg` to that
agent: one per worker terminal `done` / `blocked` / `error` (`blocked`/`error` →
msg kind `error`; phase stays in text), and one at run end with `ref` pointing at
`.orch/integrator-report.md`. Markers are per `ORCH_RUN_ID` so a retry/AFK re-run
notifies again (silent no-op without `cdamux` or parent id —
[ADR-011](../foam/decisions/ADR-011-cdamux-unified-state-model.md) §5).
Orchestrator ↔ worker messages use `cdamux msg send|read` (`inbox/<agent-id>.jsonl` +
`.cursor`, ≤ 2 KB/line). Fleet and the tailnet web show `✉N` unread badges and `?` on
workers with a pending `ask`; answering from the composer / send form uses
`kind=answer`. Start an orchestrator with `cdamux orch new` (or Fleet spawn role
*orchestrator*) — skill `cda-orchestrator`. Cross-project: `cdamux orch new --global`
(`scope=global`, cwd `$CDAMUX_HOME/global`; Fleet **o** then **g**). Interactive workers:
`cdamux worker spawn|ls|peek` (needs `$CDAMUX_AGENT_ID`; worktrees under
`[worktrees].root` or `$CDAMUX_HOME/worktrees`; `spawn --repo <path|project>` targets
any discovered project from outside a git cwd; default first message includes the
worker preamble for `cdamux msg`). Spawn refuses when live workers already meet
`[orchestrator].max_workers` (default 6, `0` = no cap; count = `role=worker` +
live tmux host + live parent orchestrator, excluding status `done`/`error` — missing
status counts, `idle` keeps its slot for 10 min; dormant hosts and workers of a dead
orchestrator never count; all projects). `cdamux worker kill <name> [--subtree]`
frees a slot for good (never respawned by `restore`; an orchestrator kills only
`done` / `idle` / `error` workers, plus `blocked` ones with `--force` on the maintainer's
order); `cdamux worker reap` kills every
finished worker of the caller whose PR is merged or closed, or that left no commit.
`worker spawn --from-wip` hands the target checkout's uncommitted work (not ignored files)
to a Claude worker as a patch under `$CDAMUX_HOME/wip/`, leaves the checkout untouched and
prints the `git -C <path> stash push -u` line that cleans it. `cdamux msg escalated
<ask-id>` (the asked orchestrator, or you) stops the 15-min blocked alert for an ask
already passed on to the maintainer.
`worker spawn` / `orch new` take `--tier small|medium|large|xxl` (the tier table above) or
`--model <id>`; `cdamux restart <orchestrator> --fresh` starts a new conversation for the
same orchestrator (`cdamux/docs/restore.md`). A message wakes its recipient by kind:
`ask` / `error` / `answer` / `relay` at once, `done` after
`[orchestrator].done_wake_secs` (default 300), `report` only with the next wake, at most
`report_wake_secs` (default 1800) later (`cdamux/docs/architecture.md`). Spawn also refuses below
`[worktrees].min_free_gib` free on the worktree filesystem plus the size of the checkout
it is about to create (default 40, `0` = off), and when `df` cannot be read.
`cdamux worker clean [--dry-run] [--root DIR]` deletes `[worktrees].disposable` build
dirs (default `target`, `node_modules`, `.nuxt`, `.output`; git-ignored only) in
worktrees cdamux or orch.sh created (a `cdamux-managed` marker in the worktree's git
dir, or a registry agent's `cwd`; never a hand-made worktree) whose PR is merged or closed, or whose session is gone and own
commits are in the default branch — never with an open PR, a live unfinished session,
or when tmux cannot be listed; each spawn also runs it in the background (one pass at a
time, log `$CDAMUX_HOME/logs/worker-clean.log`, ADR-017). Small hosts: set
`min_free_gib = 0` (and `ORCH_MIN_FREE_GIB=0` for orch.sh) to turn the guard off.
`cdamux restore <orch>` rebuilds the
orchestrator host and its workers (resume by id when recorded; a claude id whose
conversation never started relaunches fresh with its first prompt, #532). Retention:
`cdamux state gc` (optional `--retention-days N`, or `--unrestorable` for N = 0)
archives then removes done/error agents and finished runs with no live host older
than `[state].retention_days` (default 14; `0` = now) into `$CDAMUX_HOME/archive/`;
dormant resumable agents stay, orphan inbox files go too. Aborts if tmux sessions
cannot be listed. `cdamux orch new` runs it first. One state home: export
`CDAMUX_HOME` (e.g. `/cda/cdamux`) everywhere; spawned panes inherit it, and
`cdamux state migrate-home [--apply]` archives the legacy `~/.local/state/cdamux`.
`cdamux restore --last-orch` prunes unrestorable stubs then restores the last
global orchestrator and every in-flight session (see [cdamux/docs/restore.md](../cdamux/docs/restore.md)).
Layout, ids, delivery and restore: [cdamux/docs/architecture.md](../cdamux/docs/architecture.md)
§ State root.

See [graph-orchestration.md](graph-orchestration.md).
Graphify install stays in **aitools** only — never `install.sh`
([ADR-001](../foam/decisions/ADR-001-host-tools-vs-kit.md)).

## `cda-floorplan` map location

Skill: `skills/tools/cda-floorplan/` (vendored Floorplan v0.3.0). Output, first match:

1. `<project>/foam/floorplan/` + note `foam/floorplan.md` when `foam/` exists
2. `$CDA_FOAM_HOME/projects/<repo>/floorplan/` (+ sibling `floorplan.md`) when `CDA_FOAM_HOME` is set
3. else `<project>/floorplan/` (kept fully out of git)

Under foam / `CDA_FOAM_HOME`, commit `architecture.json`, `descriptions/`, and the note; generated HTML/graph helpers are gitignored. No `CLAUDE.local.md` block.

## On-disk state (under the target repo)

| Path | Purpose |
| ---- | ------- |
| `.orch/worktrees/` | Per-issue worktrees |
| `.orch/run/` | Worker exit codes / per-worker progress artefacts (no `status.json`) |
| `$CDAMUX_HOME/runs/<run_id>.json` | Live orchestration graph (via `cdamux state`; Fleet / API) |
| `.orch/integrator-report.md` | Post-run synthesis (multi-worker); the integrator itself runs in a throwaway `.orch/worktrees/integrator-<run>` |
| `.orch/run/settings-<worktree>.json` | Claude Code permission allowlist rendered for that worktree (`--settings`) |
| `.orch/headless/` | Headless prompt copy |
| `.orch/auto.lock` | orch-auto mutex (same `flock` / `.d/` fallback as `orch.lock`) |
| `.orch/orch.lock` | orch ready-pickup / pr-fix mutex. Without `flock` it is the dir `.orch/orch.lock.d/` holding the owner `pid`; a dead pid is taken over |
| `.orch/worktrees/` | Per-issue worktrees (prune with `orch-cleanup.sh`) |
| `.orch/auto/*.log` | orch-auto run logs (newest 50 kept) |

## Worker permissions

Every Claude Code worker (orch.sh roles and `cdamux worker spawn`) runs
`--permission-mode dontAsk --settings <file>` with the allowlist and `git push`
guard hook in
[`templates/worker-settings.json`](../skills/core/cda-dev/templates/worker-settings.json)
(same file as `cdamux/config/worker-settings.json`): push only as `git push [-u]
[--force-with-lease[=refs/heads/<own>[:<sha>]]] origin HEAD:refs/heads/<own>` (one plain
line, no push-redirecting git config; `push.autoSetupRemote` and the URL-scoped helper of
`gh auth setup-git` are fine), no merge, no plain force push, no push to the default
branch, no `sudo`, no global install. A worker may create local branches (`git switch -c`, `git checkout -b`) and
apply patches (`git apply <file>`, one plain line from its worktree, never
`--unsafe-paths`). Repo tooling runs as plain lines: cargo,
make, just, `npm|pnpm run`, `node <file>`, worktree scripts (`bash|sh|source|.|./|scripts/`),
optionally behind `mise exec --` / `nix develop [.#<attr>] -c`, syntax checks (`bash|sh -n
<file>`, `shellcheck <files>`), plus the kit scripts `install.sh` linked:
read-only `doc-hygiene.sh --check|--report`, and `migrate-layout.sh <worktree>
[--dry-run]` on that worker's own worktree only, and flake maintenance in the worktree (`nix flake update
<input>`, `nix flake lock --update-input <input>`, `nix flake check`, `nix build .#<attr>
[--no-link] [-L] [--dry-run]`, `nix eval .#<attr> [--raw|--json]`; no `nix run|shell|
profile|copy`, `darwin-rebuild`, `nixos-rebuild`), `mise ls-remote <tool>`, `mise registry
[<tool>]` and `mise install [<tool>[@<version>] …]` from the worktree, and read-only `git
log|diff|show|ls-tree|hash-object` (no `-w`). No web tool by default: `cdamux worker spawn
--web` is research / study only (ADR-019 amendments 2026-12-07 / 12-08 / 12-14). Claude adds
`WebSearch` and `WebFetch`. Codex gets live web search and sandbox network. Grok (macOS)
drops `--disable-web-search`, allows `WebFetch`, and opens the proxy to any host name.
Cursor's process gets `GROK_WEB_FETCH=1` and `--allow` for
`WebFetch(*)` and `WebSearch` (not written to `~/.grok` or `~/.cursor/cli-config.json`);
without the flag it gets `--disable-web-search` and `GROK_WEB_FETCH=0`. The allowlist above
is the `--guard=text` form (Claude only, one release; ADR-019, superseded by ADR-028). The
text-guard history that follows (Codex `CODEX_HOME`, Grok, Antigravity) is kept for the
amendments; the default is `--guard=sandbox`, described below. Codex workers got the same
allowlist through their own `CODEX_HOME`
(`$CDAMUX_HOME/codex/<session>`: OS sandbox profile with workspace-only writes, secret
dirs unreadable, no network or web search without `--web`, a fail-closed `PreToolUse`
guard); their git never leaves the sandbox and they publish with `cdamux worker push`,
`cdamux worker fetch` and `cdamux worker pr-create` (hardened git on the own branch;
amendment 2026-12-08). On macOS, `grok` (Grok Build) workers run whole-process under the
cdamux OS sandbox (`cdamux worker sandbox-run`: Seatbelt profile, a CONNECT proxy allowing
Grok's own domains, a broker for `cdamux msg` / the helpers / status hooks, the owner's
dedicated key in `$CDAMUX_HOME/keys/grok`; amendment 2026-12-08 (c)); `--guard=sandbox`
also runs on Linux under bubblewrap (user namespaces required: spawn probes
`bwrap --unshare-user --ro-bind / / true` and refuses naming the fix, e.g.
`kernel.apparmor_restrict_unprivileged_userns=0` on Ubuntu 24.04; the proxy is reached through
a loopback forwarder, never `--share-net`; the client's install and the `PATH` symlinks are
followed, whatever the distro, and spawn refuses a client it could not read, see
`cdamux/docs/client-parity.md`); `cursor` stays the
legacy `cursor-agent`. `cdamux worker spawn --unguarded` and `[agents.<id>] unguarded`
are gone (ADR-028, #688): an old `unguarded` key in `config.toml` is ignored. orch.sh still
runs the text guard: with an `ORCH_AGENT` other than the `claude` on PATH (Codex included)
it needs `ORCH_UNGUARDED=1` (follow-up: orch.sh leaves the text guard).

Any CLI that speaks the Agent Client Protocol (`gemini --acp`, `grok agent stdio`,
`goose acp`, `copilot --acp`, `codex-acp`, `claude-agent-acp`) runs as a worker from one
free `[agents.<name>]` block, no Rust change per CLI (ADR-030):

```toml
[agents.gemini]
client  = "acp"
command = "gemini --acp"
# Hosts the sandbox lets it reach (`*.domain` or `host`). Omit: any host, as `--web`;
# writes stay confined to the worktree either way.
domains = ["generativelanguage.googleapis.com"]
```

`cdamux worker spawn --agent gemini` runs `cdamux acp run -- <sandbox-run … -- command>` in
the pane: the bridge stays outside the sandbox (it writes the event log), starts the CLI inside
it, opens a session (`initialize`, `session/new`), sends the first prompt, and turns every
line typed into the pane (an ADR-018 wake line) into a `session/prompt` turn. It prints a
minimal transcript (agent text, one `[tool]` line per tool call) and appends `tool.call`,
`usage`, `agent.turn` and, when the agent ends, `agent.exit` to the log (`docs/events.md`).
The CLI's own credentials must be reachable inside the sandbox (an env key, not `~/.<cli>`).
Not in v1: `--account`, `--tier`, `cdamux restore` (the persisted client is `acp`, no
resume command), and the interactive pickers do not list these blocks.

`cdamux worker spawn --guard=sandbox` (ADR-028; the default since #688) runs any of claude,
codex, cursor, gemini, grok, opencode and antigravity inside that same OS sandbox, whatever its own
guard: one `BoundaryPlan` (read set, write set, network allowlist, broker socket) rendered
to a Seatbelt profile (macOS) or bubblewrap (Linux). Writes stay in the worktree, its git
dirs, the worker's sandbox dir and the build temp dirs; the network is the CONNECT proxy
(the client's own domains, or any host with `--web`) and the broker, so git over the network
stays behind `cdamux worker push|fetch|pr-create`. The client's dedicated key is read from
`$CDAMUX_HOME/keys/<client>` when present; a Claude worker needs it or a `claude
setup-token` subscription token in `$CDAMUX_HOME/keys/claude-oauth` (mode 0600, wins over
the key), its config dir being empty (hosts and login: `cdamux/docs/client-parity.md`). No client gets a text guard inside it: Claude's
settings allow every shell command but 15 deny patterns, and Codex keeps its exec-policy
rules (Codex runs with `--sandbox danger-full-access`: its own Seatbelt cannot nest). The
flag is recorded on the agent, so `cdamux restore` keeps the sandbox. Not combinable with
`--account` yet. `--guard=text` keeps the ADR-019 text guard for one release, for Claude
only; `--from-wip` needs it (the sandbox cannot read the patch).

Gemini CLI (`gemini`) is a native adapter (ADR-030) unless the slot says `client = "acp"`: the
`[agents.gemini]` example above then runs the ACP client with `command = "gemini --acp"`, and
the native adapter is not used. Native, the slot sets its
`command` (default `gemini`) and tier flags (`-m <model>`, see `config/tiers.tsv`), like the other
clients. Under `--guard=sandbox` its own `--sandbox` is stacked inside the cdamux sandbox
(ADR-028 decision 2), and `CDAMUX_GEMINI_SANDBOX` picks the backend it reaches Gemini as
`GEMINI_SANDBOX`: `docker` (default), `podman` or `seatbelt` (`sandbox-exec`). Any other value
(for instance `none`) renders no launch line, so the spawn is refused instead of running
unstacked. Headless runs use `--output-format stream-json`; its `usage` carries tokens and an
estimated amount, never a billed one. The Gemini `settings.json` hooks block
(`BeforeTool`, `AfterTool`, `SessionStart`, `SessionEnd` → `cda-hook`) is rendered and tested but
not yet written into a worker's settings: that waits for the live check (#741).

Usage (`cdamux cost --by role-tier`): besides ACP, a print-mode run (`cdamux run`: worker,
reviewer, verifier) of Claude, Codex, Factory or Gemini logs one `usage` event per turn with
its role, tier and model. Claude and Codex are launched with
`--output-format stream-json --verbose` and `--json`; once the agent exits, `launch` ingests
the stream (only `usage`: the run loop writes `agent.exit`), idempotent when read again.
The worker log then holds JSON lines; reviewer and verifier logs are turned back into text.
Interactive Claude workers are recorded from their transcript at each turn end. The limits
are in `cdamux/docs/events.md` (`usage` and cost).

The spawn branch of a `cdamux worker spawn` worker (Claude, Codex, Grok, Cursor) is pinned
on its agent doc. `cdamux restore` and `restart` refuse the worker when the record has no
branch, which includes every worker spawned before the pin (spawn a new one), or when
`HEAD` is on another branch (switch it back, then restore).

Reads and reports typed as literal
words (no `$`, redirect or substitution; `;` `&&` `||` `|` allowed) — `grep`, `rg`, `cat`,
`head`, `tail`, `wc`, `ls`, `find`, `jq`, `sed -n Np`, read/stage `git` subcommands, `gh pr
create|view|checks|diff|list`, `cdamux msg` — are judged by their command, not by words
such as "merge" or "node" in their arguments (ADR-019 amendment 2026-12-01). Open a PR as
`gh pr create --title "…" --body-file <file in the worktree>`: `--body "$(…)"` and
heredocs are denied. `gh` is an
allowlist (optional `-R/--repo` first): `pr view|create|checks|list|diff|status|comment|
checkout`, `pr edit` of the current branch's PR, `issue view|list|comment|create`, `repo
view`, `release view|list|download`, `run view|list|watch|download` (downloads only into
the worktree), `auth status`, `search`, `help`, `version`, read-only `api` (GET, no method
override); gh writes take known flags only and post only files of the worktree, on its own
repo. A `--body-file` / `-F` may also be a scratch file (one hard link) under `/tmp` or
`$CDAMUX_HOME` (not `keys/`, `settings/`, `codex/`, `sandbox/`). `gh issue create` runs
only for a planner worker (`cdamux worker spawn --planner`, Claude only, kept by restore).
The kit's `foam-board.sh`, by its full path (kit checkout, `<claude config
dir>/skills/cda-kanban/scripts/` or `~/.claude/skills/…`), runs as `list-ready [--json]`,
`path <id>`, `reconcile`, `claim <id>` or `set-status <id> <status>` (`<id>` without a
slash) from the worktree. `rm [-f] <file>…` removes only untracked files of the worktree
(no `-r`, glob or `.git`). A denied command that
only reads (`cat`, `grep`, `ls`, `find`, `sed -n`, `git log|show|diff|status` …) is not a
blocker: the prompts tell the worker to read with its file tools and list the denial
(ADR-019 amendment 2026-12-11 (b)). Aliases,
extensions and every other subcommand are refused, as are `$`/backticks outside the
literal read lines, wrappers (`env`, `eval`, `xargs`, `timeout`, `nohup`, `sudo`, …),
`VAR=` prefixes other than `UPDATE_GOLDEN` / `CDAMUX_UPDATE_SNAPSHOTS`, `cargo --config|-Z`,
inline interpreter code (`python -c`, `perl -e` …), `awk`, `sed` beyond `sed -n Np`, `npx`
/ `pnpm dlx`, git global options, `find -exec*`, `rg --pre|--hostname-bin`, `git --output`
and `git format-patch`. gh writes target only a number of the current repo.
Anything else is denied, headless and interactive alike (no dialog); the worker
escalates to the maintainer, the orchestrator never relays an approval
([ADR-019](../foam/decisions/ADR-019-worker-permission-boundary.md)). Your own Claude
allow rules still add up (a template deny always wins). This stops typed commands, not
code a worker writes and runs through the repo's tooling: branch protection on the
default branch is the real guard.

The guard hook runs the `cda-hook` binary (`cda-hook push-guard`; PRD-533), not node. cdamux looks for it in `CDA_HOOK` (absolute path; when set,
only there), next to the running `cdamux` (the Nix package installs both), then on `PATH`;
orch.sh in `CDA_HOOK`, then on `PATH`. Without it no guarded worker starts (`orch: cda-hook
not found …`). Build it with `nix build .#cda-hook` or `cargo build -p cda-hook` in
`cdamux/`. A dev `cdamux` run from `cdamux/target/debug/` uses the `cda-hook` beside it:
rebuild both (`cargo build`, not only `-p cdamux-cli`) after a guard change.

`cdamux worker spawn --here` lets the worker edit
that checkout; prefer a worktree. codex
runs `exec --sandbox workspace-write`, cursor-agent `-p --trust` without `--force`
(`--trust` skips the workspace-trust prompt, not command approval); their
allowlists live in their own CLI config.

### Nix cache of sandboxed workers

`~/.cache/nix` is not writable in the sandbox. A worker whose checkout has a `flake.nix`,
`shell.nix` or `default.nix` gets `NIX_CACHE_HOME=$CDAMUX_HOME/sandbox/<host>/nix-cache`:
private, empty at spawn (`/nix/store` stays shared, nothing is copied). Other projects get
none. It is emptied when it passes 2048 MiB (checked every minute, so it can overshoot
between checks; the cap guards against accidental growth, not a hostile worker). A directory
that cannot be listed counts as over the cap. It is removed by `cdamux worker kill` / `reap`,
and `cdamux worker clean` removes the ones no worker runs on (a renamed session is kept).
cdamux never changes a permission there: a directory a worker locked stays on disk, is
reported, and its host name is not reused until you delete it (`chmod -R u+rwX` it first,
once no worker runs on it). `worker spawn` adds the cap to the `min_free_gib` check.
Worst case on disk: the cap times `[orchestrator].max_workers`, plus such locked leftovers.

One project can use your own cache instead, set in the **user** config only:

```toml
[worker]
nix_cache_max_mib = 2048   # default; 0 = no cap

[worker.projects."~/dev/nixos-config"]   # main checkout path
default_nix_cache = true
```

Its sandboxed workers write `~/.cache/nix` (no cap, never cleaned by cdamux). **Risk:** your
own `nix` trusts that cache, so a worker of that project can influence what you later
evaluate and build outside the sandbox.

Read at spawn and restore. Flake inputs not already in the store need a host the proxy allows.
The sandbox also sets `MISE_TRUSTED_CONFIG_PATHS` to the worktree, so its `mise.toml` is
trusted inside the sandbox only; `mise env` is never run on the host.

#### Dev shell of a flake project

`PATH` comes from your pane, so tools that exist only in a dev shell (`node`, a JDK) are
missing. Opt a project in, in the **user** config:

```toml
[worker.projects."~/dev/my-app"]
dev_shell = true
```

At spawn, before the worker exists, cdamux fetches `origin/<default>` from the remote into a
new repository under `$CDAMUX_HOME/devshell-src/` (removed afterwards; never the worktree,
whose git objects workers can write) and runs `nix print-dev-env --json` on it **on the host**.
A base that could not be fetched refuses the spawn; `--here` computes nothing. The flake is
evaluated and built by your nix daemon (10 minutes at most); the shellHook is not run. Only
`PATH`, `JAVA_HOME`, `JDK_HOME`, `ANDROID_HOME`, `GRADLE_HOME` and `MAVEN_HOME` entries under
`/nix/store` reach the worker. Restore reuses the stored values while the project stays opted
in. A failing flake refuses the spawn. `flake.nix` only, not `shell.nix`; submodules are not
fetched.

### Per-project command opt-in

A project can add command prefixes to its Claude workers' allowlist, in the **user** config
(`~/.config/cdamux/config.toml`; a file in the repo is not read, since a worker could edit
it):

```toml
[worker.projects."~/dev/my-app"]   # main checkout path
allow = ["pnpm exec dotenvx", "dotenvx"]
```

Each entry allows that command, alone or with arguments, as one plain line (no pipe, quotes
or `$`). Push and `gh` rules and every deny rule still apply. An entry that is empty, holds
a shell metacharacter or `*`, or is a bare shell, interpreter or runner (`bash`, `pnpm`,
`pnpm exec`, `npx`, `env`, `sudo`, `git`, `gh` …) refuses the spawn. Opting in a tool that
runs other commands (`dotenvx run -- …`) lets the worker run anything through it. Read at
spawn and restore; `cdamux worker spawn` workers only (not `orch.sh`, not Codex).

`cdamux config check [--allow <entry>]… [--project <path>]` applies the same rules without
writing anything: every entry of the config, or only the given ones, or one project's (plus
`root<TAB>path` when a `[[projects.roots]]` entry holds its main checkout). Accepted entries
print as `ok<TAB>entry`. Exit 1: an entry is refused; exit 2: the config does not load.

The skill `cda-onboard` (`audit`) proposes the root and the entries from the project's own
tooling and reports other gaps. `--apply` appends to this file, never rewriting a line; it
writes nothing when `CDAMUX_AGENT_ID` is set or the file is Nix-managed (it prints the TOML
and a host-config prompt). It also writes `<project>/.cda/onboard.json` (commit it):
`schema`, `kit_rev` (Nix store path of the kit; a checkout install records
`<path>@<commit>`), `cdamux_version`, `modules`, `audited_at`.

Claude accounts (PRD-513): `[agents.claude.accounts]` maps a label to a Claude config dir
and `default_account` names the default (see `cdamux/config/cdamux.example.toml`).
`cdamux worker spawn --account <label>` (and `cdamux spawn --account <label>`) runs that
Claude session with `CLAUDE_CONFIG_DIR=<dir>`, after the boundary above is rendered, so
the account never changes the worker flags. Without the flag a worker inherits its
caller's account, then `default_account`. `cdamux restore` relaunches on the recorded
account, and refuses when its label is no longer configured. An unknown label, a missing
dir, or a dir whose `settings.json` allows a whole tool (`Bash`, `Bash(*)`, `Edit`, `Write`
without a narrower pattern) is refused before anything is spawned: allow rules of every
scope add up, so such a rule would reopen the allowlist (narrow user allows stay the
accepted residual noted above).

`cdamux account add <label> <dir>` prepares such a dir: it creates it, links `skills/`,
`CLAUDE.md`, `settings.json` and `agents/` from the primary config dir (`$CLAUDE_CONFIG_DIR`,
else `~/.claude`) without overwriting anything that exists, runs `cdamux-hooks wire claude`
for it (needs `jq`; a failure or a missing script is a printed note, not an error), writes
the label under `[agents.claude.accounts]`, and prints `CLAUDE_CONFIG_DIR=<dir> claude /login`
for you to run. cdamux never logs in nor reads credentials. Wiring rewrites `settings.json`
in place, so a linked one becomes the account's own copy (the primary file is untouched).
Repeating the command changes nothing; a label already pointing to another dir is refused.
`cdamux account list` prints label, default marker, a login presence check (a
`.credentials.json` or `.claude.json` file exists; nothing is read) and dir.

Codex accounts work the same way with `[agents.codex.accounts]` (label → Codex home) and
`default_account` under `[agents.codex]`; labels are per client, so a Claude caller's
account is not inherited by a Codex worker. A Codex worker keeps its own `CODEX_HOME`
(boundary above); the account only changes whose `auth.json` is linked into it, and that
home is unreadable in the sandbox like the user's. A home without `auth.json` (a keyring
login) is refused before anything is spawned, with the login command to run; `cdamux restore`
relinks the recorded account. Codex accounts apply to workers: `cdamux spawn --account` on a
Codex session is refused.

With accounts configured, Fleet shows the recorded account as `@<label>` after the agent
(session rows, `claude@perso`; worker rows, `[claude·hard@perso]`; the web list as an
`@<label>` badge), and the TUI New session modal gets an `account` dropdown (`A` cycles:
`default`, then each label) for a plain Claude session; it is hidden for another agent, a
shell or an orchestrator. The pick is the same as `spawn --account`; `default` resolves
to `default_account`. Nothing shows when no accounts are configured. The web dashboard has
no New session form.

## Systemd env file

Example: `skills/core/cda-dev/templates/systemd/cda-orch-auto.env.example` →
`~/.config/cda-orch-auto.env`. At minimum set `ORCH_REPO` to an absolute path.
Ensure agent CLIs and `gh` are on `PATH` for the user systemd session.

## `install.sh` and agent homes

`./install.sh` symlinks skills (and Cursor agents/plugins) into each enabled
tool's config dir. Override roots with `CURSOR_HOME`, `CLAUDE_CONFIG_DIR`, and
`XDG_CONFIG_HOME` (opencode). It links every skill under `skills/` and removes dangling
links to a skill that left it (archived under `archive/skills/`, or renamed); other links
are kept.

Opt-in companion flags (never on by plain install):

| Flag | Effect |
| ---- | ------ |
| `--cdamux-hooks` | Wire cdamux agent status / sub-agent ledger hooks |
| `--force` | Also rewire Claude hooks that run from the Nix store (see [Claude hooks from the Nix store](#claude-hooks-from-the-nix-store-cdaaitools)) |
| `--cdamux-nav-bind` | Managed Alt-N → `cdamux nav` fragment under `$CDA_AITOOLS_HOME` + marked `source-file` in `~/.tmux.conf` ([ADR-014](../foam/decisions/ADR-014-cdamux-dedicated-navigator-session.md)) |

`--uninstall` removes both. Nix equivalent for the nav bind:
`cda.aitools.cdamux.navBind.enable` (needs `deploy.enable`; see `aitools/README.md`).

### Cursor rules (manual)

Cursor does **not** auto-load kit rules from disk. Copy or paste the contents
of `rules/*.md` into **Cursor Settings → Rules for AI** yourself (see also
`rules/nix-develop-shell.md`). Per-repo workflow lives in the project's
`AGENTS.md`; `install.sh` does not copy `rules/` into `~/.cursor`.

### KISS hooks (`--hooks`, default on)

When hooks are enabled, the kiss hooks are merged into each tool's hook config
(needs `jq`; idempotent). Every hook runs `cda-hook kiss <hook> <kit>/skills/quality/cda-kiss/SKILL.md`
(no node; the rules are read from that `SKILL.md` at run time):

| Tool | Hook file | Events |
| ---- | --------- | ------ |
| Cursor | `$CURSOR_HOME/hooks.json` | `sessionStart`, `beforeSubmitPrompt` |
| Claude Code | `$CLAUDE_CONFIG_DIR/settings.json` | `SessionStart`, `SubagentStart`, `UserPromptSubmit` |
| opencode | `$XDG_CONFIG_HOME/opencode/plugin/kiss.mjs` | thin plugin spawning `cda-hook kiss opencode-*` |
| Antigravity | `$GEMINI_HOME/config/hooks.json` | named hook `kiss`: `SessionStart`, `PreInvocation` |
| Grok Build | `$GROK_HOME/hooks/cda-kiss.json` | `SessionStart`, `SubagentStart`, `UserPromptSubmit`, `PreToolUse` |

The commands name `${XDG_STATE_HOME:-~/.local/state}/cda/bin/cda-hook`, a link `install.sh`
points at the first `cda-hook` that has `kiss`: `$CDA_HOOK`, then the one on `PATH`, else a
`cargo build --release -p cda-hook` it runs into `${XDG_STATE_HOME:-~/.local/state}/cda/target`
(re-run at each install, incremental), else an earlier such build. With none of them,
`install.sh` prints one `warn:` line, wires no kiss hook and still exits 0. Get a binary
with `nix build .#cda-hook` (then put it on `PATH`) or install `cargo`, and re-run.

Claude assembles global instructions from `rules/` into `CLAUDE.md` when Claude
is enabled; that path is separate from KISS hooks.

### Claude hooks from the Nix store (`cda.aitools`)

On a Nix host the module owns the Claude kit hooks: `cda.aitools.cdamux.hooks.enable`
and `cda.aitools.kissHooks.enable` write literal store paths (both run the packaged
`cda-hook`, no node) into `settings.json`, replacing checkout entries and the kiss status line; foreign
hooks and a foreign status line are kept. Other tools keep the stable
`~/.local/share/cdamux/hooks` link. `install.sh` then skips each store-managed Claude
set (kiss, cdamux) with a warning; `--force` points them back at the checkout.

Install step (maintainer):

1. In the host flake: `nix flake update <kit input name>`.
2. Set `cda.aitools.cdamux.hooks.enable = true;` and `cda.aitools.kissHooks.enable = true;`
   (and `cda.aitools.cdamux.hooks.claudeConfigDir` when `CLAUDE_CONFIG_DIR` is not `~/.claude`).
3. Rebuild (`nixos-rebuild switch` / `darwin-rebuild switch`).
4. `systemctl --user restart cda-cdamux-hooks` (Linux), or log in again.
5. `cdamux restart --all`.

Proof (must print nothing; a hook you added by hand shows up as a foreign entry):

```bash
jq -r '(.. | .command? // empty)' "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/settings.json" | grep -v /nix/store/
```

When `CDA_GRAPHIFY=1` and `<repo>/graphify-out/graph.json` exists, the Claude /
Cursor SessionStart hook injects a pointer to `graphify-out/GRAPH_REPORT.md`
instead of the cheap repo map. Off or missing graph → repo map unchanged.
`rules/03-graphify.md` and code-reading skills carry the same rule.

# ADR-017 — Worktree build-cache cleanup and spawn disk guard

- **Status**: accepted (amended 2026-12-31: more is removed automatically, see the last amendment)
- **Date**: 2026-11-23
- **Tags**: #tooling #cdamux #disk

## Context

Every cdamux worker and every orch.sh issue gets its own git worktree. Build caches
stay there after the work is merged: one Rust worktree `target/` reached 9.7 GB, the
kit's `cdamux/target` about 2 GB each, and dozens of finished worktrees filled the
maintainer's disk twice in one week. Node projects pile up `node_modules`, `.nuxt` and
`.output` the same way. Removing whole worktrees or branches stays a human call
([[ADR-003-cda-aitools|ADR-003]] keeps orch worktrees local and manual).

## Decision

1. **Config** — `[worktrees].disposable` (default `["target", "node_modules", ".nuxt",
   ".output"]`) lists build dirs that may be deleted. An entry without `/` matches a
   directory name at any depth; with `/`, an exact path relative to the worktree.
   Absolute paths and `..` fail config parsing. `[]` turns cleanup off. One global list:
   the defaults cover Rust and Node, and only git-ignored dirs are touched, so a
   per-project list is not needed yet.
2. **Only git-ignored dirs** — candidates come from `git ls-files --others --ignored
   --exclude-standard --directory`; each must resolve inside the worktree and not be a
   symlink. Only worktrees cdamux or orch.sh created are scanned: linked (git dir ≠
   common dir, so never a main checkout or a submodule), on a branch (never a detached
   HEAD), and either carrying the `cdamux-managed` marker in the worktree's own git dir
   (`.git/worktrees/<name>/`) or known to the registry — an agent's `cwd` is the
   worktree or inside it, or an agent's `run` + `name` give `<worktree root>/<run>/<name>`
   (spawned before `cwd` was recorded). `repo` never counts (`--here` writes it). Spawn
   and orch.sh (issue, graph and pr-fix worktrees) write the marker at creation; a clean
   pass marks registry-known ones, so they stay candidates after state GC; orch.sh
   adopts pre-existing worktrees under its own `.orch/worktrees/`, where only it creates
   them. A hand-made worktree is never a candidate, whatever its branch name. Tracked or
   untracked work, the worktree and its branch are never removed.
3. **Finished for good** (pure `clean_verdict`): PR merged or closed (`gh pr list
   --head <branch> --state all`), or no PR, no live session and at least one commit of
   the branch's own (after its reflog creation point) already in the default branch —
   a branch with zero commits is never finished. Kept: a live tmux session rooted in
   the worktree whose agent is not `done`, an open PR, a PR state `gh` cannot read, or
   any failure to list tmux sessions (no server or another socket: fail closed).
4. **Entry points** — `cdamux worker clean [--dry-run] [--root DIR]` (manual, prints
   the size per worktree); a successful `cdamux worker spawn` starts it in the
   background (log `$CDAMUX_HOME/logs/worker-clean.log`); an exclusive lock
   (`logs/worker-clean.lock`) makes any concurrent pass a no-op; orch.sh
   runs it on `.orch/worktrees` at the end of ready-pickup and pr-fix when cdamux is on
   PATH.
5. **Disk guard** — `cdamux worker spawn` refuses when the worktree filesystem has less
   than `[worktrees].min_free_gib` free plus the checkout about to be written (tracked
   blob sizes of the repo `HEAD`; `0` = off), listing the five largest folders, why each
   is still there, and the clean command. Worktree records are pruned on the host only
   (`cdamux worktree prune` refuses in a sandbox). orch.sh applies
   the same check before creating a worktree (`ORCH_MIN_FREE_GIB`). Both fail closed,
   with a message naming the `0` bypass, when `df` cannot be read.
6. **Crash / Ctrl-C** — orch.sh's exit handler, after a run started and before it
   finished, marks its in-flight workers `error` (board and registry), the run
   `blocked`, sends the parent a `kind=error` message, runs
   `orch_free_build_dirs` (finished worktrees only: an interrupted worktree keeps its
   build dir for the retry) and releases the run lock.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Auto-detect by manifest (`Cargo.toml` → `target`) | Misses nested workspaces (`cdamux/target`) and monorepo `node_modules`; the git-ignored filter already makes a name list safe |
| Shared `CARGO_TARGET_DIR` / sccache | Owner decision (2026-11-23, Q12): parallel workers would serialize on cargo's build-dir lock; Rust only |
| Branch-name heuristic for candidates (`worker/…`, `feat/<id>-issue-<id>`) | A hand-made worktree on such a branch was "managed"; replaced by the registry (Q13) |
| Fail-open disk guard | A `df` error let spawns fill the disk silently (audit L8) |
| Remove finished worktrees entirely | Loses inspectable state; a human decision (orch-cleanup.sh stays manual) |
| Hook into `cdamux state gc` | Not run automatically; `gh` calls would slow a pure state pass |

## Consequences

- **Positive**: merged work stops holding gigabytes; spawn fails early with a fix
  instead of a full disk mid-build.
- **Negative**: one `gh` call per finished worktree with build dirs; a worktree reopened
  after its PR merged rebuilds from scratch.
- **Constraint**: never delete outside the worktree; never touch an open PR or a live
  unfinished session.

## Amendments

- 2026-11-23 — owner decisions Q12, Q13 and audit L8: registry-scoped candidates, disk
  guard counts the checkout and fails closed, crash handler (items 2, 5, 6).
- 2026-12-20 — [[ADR-028-effect-based-worker-boundary|ADR-028]]: the worker sandbox write set includes the build caches.

## Amendment 2026-12-31: automatic removal (D2)

Maintainer decision D2 of the [[../plans/PLAN-factory-throughput|factory plan]]. Implemented by slice 1.8 (see "As implemented" below).

cdamux may remove, without asking:

1. the temporary folders of ended sessions;
2. the git-ignored build folders of a finished worker, **even when its PR is open**;
3. the **whole worktree** of a finished worker when it is clean and fully published (the branch stays).

The worktree of a failed worker is kept 7 days. **The first week is dry runs only**: they list what would be removed, with sizes.

Never removed: a dirty worktree, one with unpublished commits, one of a live or resumable worker, one made by hand. Safeguards of slice 1.8: one setting turns it all off, removal runs on the host only and follows no symlink.

This changes: decision 2 ("the worktree … never removed"), decision 3 ("Kept: … an open PR"), the constraint "never touch an open PR" and the rejected alternative "remove finished worktrees entirely". The rest holds. **Accepted cost:** a removed worktree must be recreated from its branch to be inspected.

### As implemented (slice 1.8, 2026-12-31)

`cdamux worker clean`; exact rules in `cdamux/docs/architecture.md`.

- **Live** = any tmux session in the worktree or hosting one of its agents, `done` included;
  decision 3 no longer lets a `done` session be cleaned under. **Resumable** = a session
  restore record. Both keep everything, so a `done` worker is collected once killed or reaped.
- **Finished worker** = `worker spawn` created the worktree for it and every agent that ran
  there is `done`, or ended otherwise more than 7 days ago. Only such a worktree goes whole.
- "Never removed: a dirty worktree, one with unpublished commits" is about the worktree and
  its files: its ignored build folders still go once the worker is finished.
- **Published** = no commit missing from every remote-tracking ref. A branch whose remote
  ref was deleted and pruned after a rebase merge reads as unpublished: the worktree stays.
- A worktree holding an ignored file outside the build dirs (env, config) is not removed
  whole: nothing but known build dirs is ever lost.
- **Temp folders**: `sandbox/<host>/tmp` and `codex/<host>.tmp`, emptied, not removed.
- **Setting** `[worktrees].collect` = `auto` (7 days of dry runs from the first pass, then
  removal), `dry-run` or `off`. The dry-run week also covers the build folders that
  decision 3 already removed.

## References

- `cdamux/crates/cdamux-core/src/worktree_clean.rs`, `cdamux worker clean`
- `skills/core/cda-dev/scripts/lib/worktree.sh` (`orch_disk_guard`, `orch_free_build_dirs`)
- [[ADR-011-cdamux-unified-state-model|ADR-011]], [[ADR-015-global-and-nested-orchestrators|ADR-015]]

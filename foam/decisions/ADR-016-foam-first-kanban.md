# ADR-016 — Foam-first kanban, optional GitHub issues, worker meta auto-merge

- **Status**: accepted (2026-12-21)
- **Date**: 2026-11-19
- **Merger**: `cdamux merge` is the only command that writes the default branch ([[ADR-032-cdamux-merge-locks-queue|ADR-032]], accepted 2026-12-21). `merge-lock.sh` and `orch_merge_pr` stay as shims until epic #681. Allowlist and "workers never merge" are unchanged; review is enforced by the caller until #681 (ADR-032 decision 7).
- **Final wording 2026-12-22** ([#764](https://github.com/chatondearu/ai-dev-kit/issues/764)): see [Final wording](#final-wording-2026-12-22). Where older text below differs, that section wins.
- **Tags**: #architecture #tooling #autonomy #foam
- **GitHub**: [#404](https://github.com/chatondearu/ai-dev-kit/issues/404)
  (epic [#403](https://github.com/chatondearu/ai-dev-kit/issues/403))

## Final wording 2026-12-22

1. **The card is the contract.** Single-PR work: a `foam/board` card with `## Goal` and
   `## Acceptance` (or `## Done when`) is the contract; PRD + plan only for multi-PR work
   or an architecture decision. `doc-hygiene.sh --check` fails a `ready` card without that
   section; `cdamux task pick` refuses it as a brief.
2. **Git holds card status.** `foam/board/` is the record and git syncs it between machines.
   Every other board view is a projection of it ([[ADR-021-cdamux-live-board|ADR-021]]).
3. **`cdamux merge` is the merger** ([[ADR-032-cdamux-merge-locks-queue|ADR-032]]). Workers
   never merge. By default it checks the allowlist on the PR files and on the worktree
   diff; `--allow-paths any` is the maintainer's merge of any other PR. Every merge needs a
   review verdict ([[ADR-033-cdamux-run-parity-shim|ADR-033]], amendment 2026-12-29).
4. **Allowlist** (unchanged; one path outside it refuses the merge):

   | Allow | Path |
   | ----- | ---- |
   | yes | `foam/**`, except the two rows below |
   | yes | `prd/**`, `plans/**` (old layout, [[ADR-025-foam-holds-prd-and-plans|ADR-025]]) |
   | no | `foam/out-of-scope.md` (product scope) |
   | no | `foam/features/**` (removed; refused so that a stale branch cannot re-add it) |
   | no | everything else: `doc/`, `README*`, `skills/`, `cdamux/`, code, `install.sh`, Nix modules |

## Context

Execution status today lives on **GitHub Projects** (`cda-kanban` `gh-board.sh`,
`orch-auto` `list-ready`). That costs tokens and round-trips, conflicts with
foam as agent memory, and makes a global orchestrator (ADR-015) poll every
repo's Projects API to resume work.

The maintainer decided (2026-11-19, global orch `a-d6bz3`):

1. Project status lives in **foam**, not GitHub Projects.
2. GitHub Issues are **optional** (open one when a ticket needs GH discussion,
   `Closes`, or an external tracker).
3. Workers **self-merge** board/meta PRs after the usual local gate. No GitHub
   ruleset or automerge app.
4. A machine-local **resume index** under `$CDAMUX_HOME` (ADR-011) is a cache
   rebuilt from each project's foam board. Git is the sync.

Fleet already browses `foam/` (epic [#265](https://github.com/chatondearu/ai-dev-kit/issues/265),
[[ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]]). This ADR is the
**board SoT + orch**, not that UI. Do not reopen #265.

[[ADR-002-orch-auto-and-fast-lane|ADR-002]] still owns fast-lane vs full-lane
and the orch-auto poller. This ADR changes **where Ready is listed** and
**narrows** ADR-002's "no auto-merge" constraint to product/`doc/` diffs.

## Decision

### 1. Foam-first board

- Source of truth for card status is **`foam/board/`**, versioned in git.
- **One markdown file per card** (avoids worker merge conflicts on a shared
  board file). Readers glob `foam/board/*.md` and **skip** `README.md` and
  names starting with `_` (template). There is **no** hand-edited aggregate
  index in the repo. A file without required frontmatter is not a card.
- Status flow is unchanged: Backlog → Ready → In progress → In review → Done.
  Do not invent a second kanban.
- YAML frontmatter (required: `status`, `priority`, `updated`; optional:
  `github_issue`, `blocked_by`, `title`):

  ```yaml
  ---
  title: "feat(scope): imperative headline"
  status: backlog   # backlog | ready | in-progress | in-review | done
  priority: P1      # P0 | P1 | P2
  updated: 2026-11-19
  github_issue: 405   # omit when the card has no GitHub issue
  blocked_by: [404]   # issue numbers and/or card slugs; omit if none
  ---
  ```

- Filename: `{slug}.md`. When `github_issue` is set, prefer `{N}-{slug}.md`.
  Workers rename a card only when they own it.
- GitHub Issues are **opt-in** via `github_issue`. `gh issue` /
  `Closes #N` only for those cards. A card with no `github_issue` is still
  pickable from foam.

### 2. GitHub Projects is not SoT

- Default: **no Projects API** in list-ready, orch-auto, or status moves.
- An optional Projects **mirror** is allowed only if it is measured cheaper
  in tokens/time than foam-only. Until that measurement exists, do not
  write Projects.
- `gh-board.sh` remains for cards that opted into a GitHub issue (comments,
  `Closes`, optional board mirror). It is not the Ready oracle.

### 3. Worker self-merge of meta PRs

After verify **and** the ADR-006 independent review gate, a worker **merges
its own PR** (`gh pr merge`) when **every** changed path is in:

| Allow | Path |
| ----- | ---- |
| yes | `foam/board/**` |
| yes | `prd/` |
| yes | `plans/` |
| yes | `foam/decisions/` |
| yes | other `foam/**` that does not change product status (MOC, architecture notes, board README) |
| no | `doc/`, `README*`, `skills/`, `cdamux/` crates, application code, `install.sh`, Nix modules |

**Fail closed**: any path outside the allowlist → do not merge; report for
maintainer merge. No GitHub ruleset, merge queue, or automerge app.

This **narrows** ADR-002's "no auto-merge" and the cda-dev hard rule to
product/`doc/` diffs. Review-gate (ADR-006) is unchanged.

### 3b. Board reconcile (amendment 2026-11-23, owner decision Q10)

Nobody is left to move a card to `done` after a merge (the worker is gone; a
maintainer merge runs nothing). `foam-board.sh reconcile --pr` closes that gap:

- **Drift**: a card `in-progress` or `in-review` with a PR merged into the
  default branch on or after the card's claim day — its `updated`, or when that
  is not a `YYYY-MM-DD` date the day of the last commit touching the card (none
  → never reconciled) — whose head is `feat/<id>-issue-<id>` or which closes the card's
  `github_issue` **in this repository**. It moves to `done`.
- **Never on the default branch**: a throwaway worktree off a fresh
  `origin/<default>`, branch `board/reconcile-<stamp>`, one foam-only PR.
- **Self-merge**: through `orch_merge_pr` (rebase merge, merge lock,
  `--match-head-commit`), ADR-016 allowlist, checks green or allowed-none.
  No agent review and no repo verify: the script refuses to push unless the
  staged diff is only `status:`/`updated:` lines of existing `foam/board/`
  cards.
- **Issues**: a card's `github_issue`, if still open, is closed only after
  the board PR merged. Cards without `github_issue` touch no issue.
- **No waiting**: one try to land, no CI watch, so no run lock or pool slot
  is held on it. A PR left open (pending checks, merge lock busy) is landed
  by the next reconcile; one behind the default branch is closed and
  regenerated; red checks leave it for the maintainer. An open PR is adopted
  only from this repository (not a fork) and only if its diff against the
  merge base is still status/updated lines; otherwise it is left alone.
- **Callers** (amended 2026-12-23, owner decision, audit I7 of #961):
  `cdamux merge` only, after a successful merge, once it has released the merge
  lock; this covers a run's ADR-016 merge and the `merge-lock.sh` shim
  (`ORCH_BOARD_RECONCILE=0` turns it off). The reconcile at run start and at
  run end is **dropped**: a PR merged by hand, or a reconcile PR left open, waits
  for the next `cdamux merge` or a manual `cdamux board reconcile --pr`. One
  reconcile per repo (mkdir lock in the git common dir; dead pid, or no pid
  after a minute, is stale); the open-PR check runs under that lock, so no
  duplicate PRs.
- **`cdamux board refresh` stays read-only**: it reports drift in the index
  (`drift`) and on stderr, never commits or opens a PR. Refresh runs on every
  orchestrator turn and across many projects; writes there would race the
  orch.sh reconcile and open PRs on repos nobody is working in.

### 4. Global resume index (cache, not SoT)

- Path: **`$CDAMUX_HOME/board-index.json`** (ADR-011 state root). Readable
  with `cat` / `jq`. Optional `cdamux board` CLI is a wrapper, not a second store.
- Contents: per included project, Ready cards, in-progress, blockers
  (`blocked_by` or worker `blocked`), and open PRs the refresh can see.
- **Rebuild from foam**: refresh pulls/checks each project's `foam/board`
  (git is the sync across machines). The index is never authoritative.
- Refresh: a command the global orch runs at **turn start** and on a
  **frequent interval**. Idempotent.
- Project set: `cdamux projects`, **minus Beamy** (`beamysoftware/*`
  remotes and remotes identified as Beamy at runtime). Do not commit the
  runtime project list or host filesystem paths into this repository.
- A repo missing `foam/` or `foam/board/` is **reported in the index** and
  skipped; refresh does not crash.

### 5. Rollout

Kit dogfood first, then every cdamux project that is not Beamy. Per repo:
scaffold `foam/board`, one-shot map of existing GH issues/Projects, then
stop writing Projects. Do not open GitHub issues on those repos for the
rollout itself.

## Alternatives considered

| Alternative | Why rejected |
| ----------- | ------------ |
| Keep GitHub Projects as SoT, foam as a mirror | Token/time cost of Projects API; foam is already agent memory |
| One `foam/board.md` / generated index in-repo | Worker merge conflicts (owner constraint: 1 card = 1 file) |
| Require a GitHub issue per card | Optional by decision; foam-only cards must be pickable |
| GitHub ruleset / automerge app for meta paths | Owner: workers `gh pr merge` themselves after the local gate |
| Auto-merge `doc/` / README / skills | User-facing and product; fail closed until the owner expands the list |
| Index as a second SoT (push status into `$CDAMUX_HOME` only) | Same repo on several machines; git is the sync |
| Include Beamy in the index / rollout | Owner skip: `beamysoftware/*` and remotes identified as Beamy at runtime |

## Consequences

- **Positive**: orch-auto and the global orch resume from git-versioned
  cards; meta PRs land without a maintainer click; #265 Foam browser already
  shows `foam/board/` once files exist.
- **Negative**: agents must `git pull` before listing Ready; a stale
  worktree can pick a card that moved. The index can lag until refresh.
- **Constraint**: do not call Projects in the default Ready path; do not
  auto-merge outside the allowlist; do not treat `$CDAMUX_HOME/board-index.json`
  as authoritative.
- **Amends** [[ADR-002-orch-auto-and-fast-lane|ADR-002]]: Ready listing from
  foam; meta-path auto-merge allowed. Fast-lane / poller / systemd templates
  unchanged.
- **Does not change** [[ADR-006-review-gate-fail-closed-verify|ADR-006]],
  [[ADR-011-cdamux-unified-state-model|ADR-011]] layout (index is one more
  file under the state root), [[ADR-012-foam-browser-replaces-notes-sidecar|ADR-012]],
  [[ADR-015-global-and-nested-orchestrators|ADR-015]].

## Amendments

- **2026-11-23** (orchestration audit C2/H1, owner decisions Q4/Q5/Q26): the
  self-merge is `gh pr merge --rebase --match-head-commit` — never the repo
  default method, which `gh` cannot pick non-interactively. Before merging,
  `orch.sh` takes the per-repo `.orch/merge.lock` (`flock(2)`; manual merges via
  `scripts/merge-lock.sh merge <N>`, same checks), checks the PR head is the feature branch, fetches `origin/<default>`
  (resolved, never assumed `main`), rebases + re-runs verify + pushes the
  feature branch when it is behind, and refuses `mergeable=UNKNOWN`. A repo
  that disallows rebase merges, or any failed step, is an `error` (no fallback
  method, never reported `done`). The owner enables branch protection
  "require branches to be up to date" on this repo. The same pre-merge rule
  is written into skill `cda-orchestrator` for the maintainer's merges.
- **2026-12-07** (owner GO on the orch-token-workflow report, GO 4 of 7): who runs a
  merge outside the allowlist. There are three merge actors and no fourth:
  1. `orch.sh`, for meta-allowlist PRs, as decided above;
  2. the maintainer, by hand;
  3. the **cdamux orchestrator**, when the maintainer names the PR in an explicit order
     ("merge 41"): it runs `merge-lock.sh --repo <repo> merge <N>` itself, one PR at a
     time (same lock, fetch, behind → refused, `--rebase --match-head-commit`).

  Never a worker spawned to merge: a merge worker was a full agent session for one
  command the orchestrator can run, and it put a merge outside the lock's caller.
  Never a merge nobody ordered: "approved and green" is a "ready to merge" line, not
  an order. Never `gh pr merge` directly. Interactive workers still never merge
  (ADR-019 denies it). Written into skills `cda-orchestrator` (Hard rules, Done → ready
  to merge) and `cda-dev` (hard rule 4).

## References

- Epic [#403](https://github.com/chatondearu/ai-dev-kit/issues/403); children
  #404 (this ADR), #405 (skills), #406 (auto-merge), #407 (index), #408 (rollout)
- Foam browser overlap: [#265](https://github.com/chatondearu/ai-dev-kit/issues/265)
  — do not reopen
- Card contract: [[../board/README|foam/board/README]]
- [[../product/documentation-layout|Documentation layout]]
- PRD: [[../archive/prd/PRD-403-foam-first-kanban|PRD-403]]

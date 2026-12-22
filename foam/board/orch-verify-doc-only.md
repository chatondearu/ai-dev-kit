---
title: "perf(cda-dev): skip the full verify after a doc-only review fix"
status: backlog
priority: P2
updated: 2026-12-23
---

**Triage 2026-12-23 — obsolete as written; needs a new brief.** `orch_graph_worker` is no
longer called (`orch.sh` is a shim, #767 deletes `lib/`). The need may remain: `cdamux run`
has no docs-only verify scope in its loop (only `merge.rs` skips verify on a docs-only
diff). Re-brief against `run_issue.rs` if still wanted.

## Goal

In an `orch.sh` run, a fix iteration whose diff since the last **full** green verify
touches only documentation runs the light `bash scripts/verify.sh --docs` instead of the
full suite. Any other path, or no recorded full green, keeps the full verify.

Plan: [[../plans/PLAN-orch-verify-doc-only|PLAN]] (no PRD: one script change, the card
is the brief)

## Evidence (2026-12-11, `orch.sh --mode pr-fix --pr 575`)

Order of one run: fix agent → full `bash scripts/verify.sh` → grounding verifier →
independent review (`changes_requested`, doc-only findings) → review-fix agent → full
`verify.sh` again. The maintainer found the run too long.

Timeline from the file mtimes of `.orch/` in the run worktree (the log has no timestamps):

| Step | From → to | Duration |
| ---- | --------- | -------- |
| pr-fix prompt rendered → agent summary | 19:08:29 → 19:24:19 | ~16 min |
| full verify #1 (ends at the verifier prompt) | 19:24:19 → 19:29:59 | ≤ 5 min 40 s |
| grounding verifier | 19:29:59 → 19:30:17 | 18 s |
| independent review round 1 | 19:30:17 → 19:33:06 | ~2 min 50 s |
| review-fix agent (summary written 19:39:22) | 19:33:06 → ~19:39:22 | ~6 min 15 s |
| full verify #2 | ≥ 19:39:22 → still writing at 19:43:57 | ≥ 4 min 35 s |

Baseline to beat: **verify #1 ≈ 5 min 40 s at most; verify #2 over 4 min 35 s** for a diff
that needed none of it. The brief quoted ~20 min per verify: not reproduced. The run is
~35 min end to end, and the two verifies are ~10 min of it. Per-block times (cargo, nix
module evals, node self-checks) cannot be read from the log: task 1 adds them, and the
PR records the real baseline.

## How the verify is chosen today (read-only)

- `orch_resolve_verify` (`skills/core/cda-dev/scripts/lib/verify.sh`): `ORCH_VERIFY`, else
  the AGENTS.md block, else toolchain guesses. Here: `bash scripts/verify.sh`.
- `orch_run_verify` runs it. Two callers, **no** change-awareness in either:
  1. `orch_graph_worker` (`lib/graph.sh`, via `orch_loop_worker`): every iteration, so the
     review-fix iteration (`orch_review_gate`, `ORCH_MAX_ITER=1`) runs a full verify.
  2. `_orch_merge_pr_locked` (`lib/meta.sh`): only when the PR is behind the base after
     the merge lock (rebase + re-verify).
- `scripts/verify.sh` runs everything every time: `cargo build` + `cargo test`, ~25 shell
  suites, the nix module evals (`test_aitools_nix.sh`), node self-checks, doc-hygiene.

## Proposed fix (smallest safe)

Decide in the loop, inside the repo's own convention, with no new config surface:

1. After a green **full** verify on a clean worktree, `orch_graph_worker` records
   `.orch/verify-green` = `HEAD` sha + the resolved verify command.
2. Before the next verify, `orch_verify_scope <wt>` prints `docs` only when: the marker
   exists, its command equals today's, the sha is an ancestor of `HEAD`, and every path
   in `git diff --name-only --no-renames <sha>` plus untracked files passes
   `orch_verify_path_docs_only`. Otherwise `full`.
3. `docs` runs the resolved command plus ` --docs`, and only when it is exactly
   `bash scripts/verify.sh` (or the `nix develop -c` variant already in
   `_orch_verify_is_allowed`). Another repo, or another command: always `full`.
4. `scripts/verify.sh --docs` runs `doc-hygiene.sh --check` only (about 2 s here). The marker is **not** advanced by a docs-only green, so
   several doc fixes accumulate against the last full green and one code edit forces full.

`orch_verify_path_docs_only` (new, in `lib/verify.sh`, mirrors the ADR-016 predicate
`orch_meta_path_allowed`): `*.md` under `doc/`, `docs/`, `prd/`, `plans/`, `foam/`, plus
`skills/*/*/conventions.md` (no code reads that file by name: grep of `*.sh`, `*.mjs`,
`*.js`, `*.rs`, `*.nix`). Everything else is code: `skills/**/SKILL.md` and `prompts/`
(tests render them), `AGENTS.md` (the verify command is parsed from it), `scripts/`,
`cdamux/`, `*.nix`, any non-`.md` file. Fail closed: an empty path, a `..`, a rename's old
path (`--no-renames`) or an unreadable diff is `full`.

**Never weakened.** The merge-lock re-verify in `_orch_merge_pr_locked` is unchanged: it
runs after a rebase onto a moved base, a tree nobody verified, and always stays full
(argued, not changed). The grounding verifier and the independent review are unchanged.
`ORCH_VERIFY` set by the user is never rewritten.

### Rejected

- **Cache `verify.sh` blocks by tree hash.** Each block would need a declared input set
  (the nix evals read the whole flake), and a wrong set silently skips real checks. Bigger,
  riskier. Revisit only if the full verify stays the bottleneck for code changes.
- **A `ORCH_VERIFY_DOCS` / second AGENTS.md block.** New config surface (PRD-90, see
  ADR-006); a convention on `scripts/verify.sh --docs` needs none.

## Open question for the maintainer

The PR #575 review-fix also edited **a comment**. A comment in a script is code by path,
so with this path set that exact diff would **still** run the full verify. Options:
(a) accept: doc-only means doc paths only (this card); (b) a follow-up that treats a
`git diff -U0` whose every changed line is a `#` comment in a `.sh` file as docs. (b) is
not in this card: a `#` line can be heredoc data or a `# shellcheck` directive, so it
needs its own tests and review. Default if no answer: (a).

## Acceptance

- [ ] `scripts/verify.sh` prints elapsed seconds per block; the PR body records the
      baseline table from one full run on this repo
- [ ] `orch_verify_path_docs_only` and `orch_verify_scope` tested in
      `skills/core/cda-dev/scripts/tests/test_verify_scope.sh` (added to `scripts/verify.sh`):
      - docs: `doc/x.md`, `foam/board/c.md`, `prd/p.md`, `plans/p.md`,
        `skills/core/cda-dev/conventions.md`
      - full: `skills/core/cda-dev/SKILL.md`, `skills/core/cda-dev/prompts/x.md`,
        `AGENTS.md`, `scripts/verify.sh`, `doc/x.sh`, `foam/x.json`, `cdamux/src/x.rs`,
        `a.nix`, `../x.md`, empty path
      - mixed diff (one doc path + one code path) → `full`; rename from a code path to a
        doc path → `full`; no marker, a different command, or a non-ancestor sha → `full`
      - a docs-only green does not advance the marker; a later code edit → `full`
- [ ] In a throwaway repo (stub agent, `ORCH_VERIFY` stub that logs its argv): a review-fix
      iteration that edits only `doc/x.md` runs the stub with ` --docs`; one that also
      edits `scripts/x.sh` runs it without
- [ ] `_orch_merge_pr_locked` still runs the full verify (existing
      `test_merge_freshness.sh` green, untouched)
- [ ] `doc/orchestration.md` and `doc/configuration.md` name the rule and the path set;
      ADR-006 gets an amendment line (verify may be narrowed after a doc-only fix)
- [ ] `bash scripts/verify.sh` green

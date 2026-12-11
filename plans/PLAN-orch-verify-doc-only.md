# PLAN — orch verify scope after a doc-only fix

- **Status**: draft
- **PRD**: none (one script change; the card is the brief)
- **Card**: [[../foam/board/orch-verify-doc-only|orch-verify-doc-only]]
- **Date**: 2026-12-11

## Summary

`orch.sh` runs the full `scripts/verify.sh` after every agent iteration, including a
review-fix iteration that only edits docs. Record the last full green, and when the next
diff touches only doc paths run `bash scripts/verify.sh --docs` (doc-hygiene only).

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-006-review-gate-fail-closed-verify|ADR-006]] | Fail closed; verify is part of the gate. No new config surface. Amend with one line |
| [[../foam/decisions/ADR-016-foam-first-kanban|ADR-016]] | The meta auto-merge allowlist stays as is; the new path set is a separate predicate |
| [[../foam/decisions/ADR-013-mise-alongside-nix-devshell|ADR-013]] | No `nix develop` wrap added; the `--docs` run needs no toolchain beyond bash |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- `orch_verify_path_docs_only`, `orch_verify_scope` in `lib/verify.sh`
- marker write + scope use in `orch_graph_worker` (`lib/graph.sh`, around line 526)
- `--docs` flag and per-block timings in `scripts/verify.sh`
- `_orch_verify_is_allowed`: `bash scripts/verify.sh --docs` (and the `nix develop -c`
  form) so an untrusted pr-fix run may execute it
- `test_verify_scope.sh`, wired into `scripts/verify.sh`; docs; ADR-006 amendment

### Out of scope

- `_orch_merge_pr_locked` re-verify (stays full), grounding verifier, independent review
- tree-hash block cache; treating comment-only code diffs as docs (open question on the card)
- other repos: they never get `--docs`

## Technical approach

1. **Timings first** (`scripts/verify.sh`): wrap each block in a tiny `step <name> <cmd…>`
   that prints `== <name> (<n>s) ==`; run it once and paste the table in the PR body.
2. **Classifier** (`lib/verify.sh`): `orch_verify_path_docs_only <path>` is a `case` like
   `orch_meta_path_allowed`: `doc|docs|prd|plans|foam` prefixes with a `*.md` suffix, plus
   `skills/*/*/conventions.md`; anything with `..`, empty, or no match → return 1.
3. **Scope** (`lib/verify.sh`): `orch_verify_scope <wt> <cmd>` prints `docs` or `full`.
   Reads `$wt/.orch/verify-green` (`<sha> <cmd>`), needs the sha to be an ancestor of
   `HEAD`, then `git diff --name-only --no-renames <sha>` ∪ `git ls-files -o
   --exclude-standard`; at least one path and all docs-only → `docs`. Any git failure →
   `full`. The suffix ` --docs` is added only when `<cmd>` is exactly
   `bash scripts/verify.sh` or `nix develop -c bash scripts/verify.sh`.
4. **Graph loop** (`lib/graph.sh`): on `docs`, run `"$cmd --docs"` through the same
   `orch_run_verify` path (`ORCH_VERIFY_TRUST` check included). On a green **full** run
   with a clean tree, write the marker. A docs-only green leaves the marker untouched.
5. **Docs**: one paragraph in `doc/orchestration.md`, the path set in
   `doc/configuration.md`, one amendment line in ADR-006.

## Tasks

- [ ] `verify.sh` per-block timings; baseline table recorded in the PR body
- [ ] `orch_verify_path_docs_only` + `orch_verify_scope` + allowlist entry
- [ ] Marker write and scope use in `orch_graph_worker`
- [ ] `scripts/verify.sh --docs`
- [ ] `test_verify_scope.sh` (classifier cases, mixed diff, rename, marker rules,
      throwaway-repo loop with a logging `ORCH_VERIFY` stub), added to `scripts/verify.sh`
- [ ] Docs + ADR-006 amendment
- [ ] `bash scripts/verify.sh` green

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A doc path is read by code or a test, so a skipped suite hides a break | Set limited to `*.md` under doc dirs + `conventions.md`; grep shows no test reads real `doc/` or `conventions.md`; `SKILL.md`, `prompts/`, `AGENTS.md` stay code |
| Stale marker after a rebase or a new verify command | Marker stores the command and needs sha ⊂ `HEAD`; otherwise `full` |
| Doc-only green hides an earlier code edit | Diff is against the last **full** green, which a docs-only green never advances |
| Untrusted pr-fix runs a new command | Only the fixed `… scripts/verify.sh --docs` strings join `_orch_verify_is_allowed` |
| The PR #575 diff still runs full (it edited a comment) | Stated on the card; follow-up (b) if the maintainer wants it |

## Verify

`bash scripts/verify.sh`

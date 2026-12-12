# PLAN — rtk-wrapped commands in the worker guard (ADR-019 amendment)

- **Status**: draft
- **PRD**: [[../prd/PRD-rtk|PRD rtk]]
- **Card**: [[../foam/board/rtk-guard-adr|rtk-guard-adr]]
- **ADR**: [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment (proposed) — rtk-wrapped commands"
- **Date**: 2026-12-12

## Summary

Complete rtk's subcommand table from the pinned OSS release, get the ADR-019 amendment
accepted, then teach `cda-hook` to judge `rtk <cmd …>` by the argv it runs and to be the
only rewriter to rtk (workers and interactive Claude; no `rtk init`, PR #592). Equivalence
tests prove no verdict changes with the prefix.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| ADR-019 point 3 | Both `worker-settings.json` templates identical |
| ADR-019 amendment 2026-11-24 | No shell parsing beyond the literal grammar; any text naming a push goes to the plain-line whitelist; a false positive is a refusal |
| ADR-019 amendment 2026-12-01 | Literal fast path judges exact argvs; it only turns refusals into allows for listed readers |
| ADR-019 amendment 2026-12-08 | `codex-guard` reads the same rules; sandbox-writable binaries refused |
| ADR-019 amendment 2026-12-10 (b) | Guard is `cda-hook`; fixtures in `tests/fixtures/guard_cases.jsonl`, `tests/guards.rs` |
| ADR-019 amendment 2026-12-11 (b) | "Guard older than the template" probe before rendering a guarded rule |

## Scope

### In scope

- The pinned OSS release's subcommand and flag list (README facts in the PRD already
  cover hooks, editions, `bypass`, `gain`, `discover`, `session`, `pipeline`, config);
  record it in the ADR draft and drop its *(to check)* marks.
- Maintainer acceptance of the amendment (status line), confirming "OSS edition only".
- `cda-hook`: rtk table, mapping, refusals, `updatedInput` rewrite after allow.
- Both templates: `Bash(rtk *)` with the probe; no rtk hook in worker settings.
- Interactive Claude: the same rewrite through the existing `cda-hook` wiring (decided).
- Tests.

### Out of scope

- Packaging and per-agent wiring of other clients ([[../foam/board/rtk-package|rtk-package]]).
- `rtk init`, pipelines, `rtk-proxy`.

## Technical approach

1. **Complete the table** (blocking): pin the OSS release; list every subcommand and
   global flag; classify each as *filters tool X*, *runs any command* (`bypass`, …),
   *own read-only* (`gain`, `discover`, `session`), *own write* (`init`, config,
   `pipeline`). Check which commands rtk's own hook rewrites, and whether a "rewrite
   only" query exists (to reuse its mapping instead of re-implementing it), and the env or
   config key that moves its data dir.
2. **Accept the amendment**: update the draft; maintainer flips the status and confirms
   OSS only.
3. **Guard** (`push_guard.rs`):
   - early step after push detection: if argv[0] (basename) is `rtk`, map via the table
     to the inner argv; unknown → refuse with "rtk subcommand not allowed for workers";
   - re-enter the normal judgement with the inner argv and the original line's literal
     status (an rtk line is literal only if the whole line is);
   - any text that mentions a push and starts with `rtk` → refuse (decided);
   - `codex_guard.rs` uses the same function.
4. **Rewrite** (decided): on allow, when the typed command has an rtk form, print the
   Claude `hookSpecificOutput` with `permissionDecision: "allow"` and
   `updatedInput.command = "rtk …"`, with rtk's data dir under `$CDAMUX_HOME/rtk/`; never
   for push lines; never when rtk is not found at an absolute path outside
   sandbox-writable dirs (then the typed command runs unchanged). Interactive Claude gets
   the rewrite through the `cda-hook` wiring it already has.
5. **Templates**: add `Bash(rtk *)`; renderers (`worker.rs`, `agents.sh`) drop it unless
   the guard exits 2 on `rtk git push origin main`.

## Tasks

- [ ] Subcommand table recorded; ADR draft corrected
- [ ] Maintainer accepts the amendment (OSS only confirmed)
- [ ] rtk table + mapping in `cda-hook`
- [ ] Rewrite output (workers + interactive Claude)
- [ ] Template rule + probe in both renderers
- [ ] Tests; `client-parity.md` row

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| rtk subcommand args differ from the tool's | Table maps per subcommand; unknown flag refused |
| Wrapper subcommands run any command | Inner argv judged by the full rule set, recursively once (no nested rtk) |
| Rewrite runs something the guard did not judge | Guard is the only rewriter on workers; rtk pinned; equivalence tests |
| Guard older than the template lets `rtk` through | Probe drops `Bash(rtk *)` |

## Test plan

- [ ] Table test: every `guard_cases.jsonl` case with an rtk form, same verdict with the prefix
- [ ] Push spellings of amendment 2026-11-24 with `rtk` → refused
- [ ] `rtk init`, `rtk pipeline add x`, `rtk rtk git status`, unknown subcommand, unknown
      flag → refused
- [ ] `rtk bypass cargo test` allowed; `rtk bypass bash -c x`, `rtk bypass gh pr merge 1`,
      `rtk bypass git push origin HEAD:refs/heads/<own>` refused
- [ ] `rtk gain`, `rtk discover`, `rtk session` allowed
- [ ] Rewrite: allowed `git status` → `updatedInput` `rtk git status`; a push line → no
      rewrite (and its usual verdict)
- [ ] Rendered settings: exactly one `PreToolUse` hook
- [ ] Probe: an old guard binary (no rtk table) → `Bash(rtk *)` dropped

## Verification

- [ ] `cargo test -p cda-hook`, `skills/core/cda-dev/scripts/tests/test_agents.sh`
- [ ] `bash scripts/verify.sh`

# PLAN — rtk-wrapped commands in the worker guard (ADR-019 amendment)

- **Status**: draft
- **PRD**: [[../prd/PRD-rtk|PRD rtk]]
- **Card**: [[../foam/board/rtk-guard-adr|rtk-guard-adr]]
- **ADR**: [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment (proposed) — rtk-wrapped commands"
- **Date**: 2026-12-12

## Summary

Verify rtk's real behaviour, finish and get the ADR-019 amendment accepted, then teach
`cda-hook` to judge `rtk <cmd …>` by the argv it runs and to be the only `PreToolUse`
authority that rewrites commands to rtk on workers. Equivalence tests prove no verdict
changes with the prefix.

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

- Reading the pinned rtk release: README, hook script / `rtk init` output, subcommand and
  flag list, data-dir writes. Record findings in the ADR draft (correct it).
- Maintainer acceptance of the amendment (status line).
- `cda-hook`: rtk table, mapping, refusals, optional `updatedInput` rewrite.
- Both templates: `Bash(rtk *)` with the probe; no rtk hook in worker settings.
- Tests.

### Out of scope

- Packaging and per-agent wiring ([[../foam/board/rtk-package|rtk-package]]).
- Interactive-session wiring.

## Technical approach

1. **Verify rtk** (blocking): pin a release; list every subcommand and global flag;
   classify each as *wraps tool X*, *wraps any command*, *own read-only*, *own write*.
   Check how its Claude hook rewrites (`updatedInput`? which commands?) and whether a
   "rewrite only" query exists (to reuse its mapping instead of re-implementing it).
2. **Accept the amendment**: update the draft with the facts; maintainer flips the status.
3. **Guard** (`push_guard.rs`):
   - early step after push detection: if argv[0] (basename) is `rtk`, map via the table
     to the inner argv; unknown → refuse with "rtk subcommand not allowed for workers";
   - re-enter the normal judgement with the inner argv and the original line's literal
     status (an rtk line is literal only if the whole line is);
   - any text that mentions a push and starts with `rtk` → refuse (proposed decision);
   - `codex_guard.rs` uses the same function.
4. **Rewrite** (if Q1 of the PRD is accepted): on allow, when the typed command has an rtk
   form, print the Claude `hookSpecificOutput` with `permissionDecision: "allow"` and
   `updatedInput.command = "rtk …"`; never for push lines; never when rtk is not found at
   an absolute path outside sandbox-writable dirs.
5. **Templates**: add `Bash(rtk *)`; renderers (`worker.rs`, `agents.sh`) drop it unless
   the guard exits 2 on `rtk git push origin main`.

## Tasks

- [ ] rtk facts recorded; ADR draft corrected
- [ ] Maintainer accepts the amendment
- [ ] rtk table + mapping in `cda-hook`
- [ ] Rewrite output (if accepted)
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
- [ ] `rtk init`, `rtk rtk git status`, unknown subcommand, unknown flag → refused
- [ ] `rtk test cargo test` allowed; `rtk test bash -c x`, `rtk proxy gh pr merge 1` refused
- [ ] Rendered settings: exactly one `PreToolUse` hook
- [ ] Probe: an old guard binary (no rtk table) → `Bash(rtk *)` dropped

## Verification

- [ ] `cargo test -p cda-hook`, `skills/core/cda-dev/scripts/tests/test_agents.sh`
- [ ] `bash scripts/verify.sh`

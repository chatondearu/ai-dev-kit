# PLAN — rtk-wrapped commands in the worker guard (ADR-019 amendment)

- **Status**: draft
- **PRD**: [[../prd/PRD-rtk|PRD rtk]]
- **Card**: [[../foam/board/rtk-guard-adr|rtk-guard-adr]]
- **ADR**: [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] § "Amendment 2026-12-12 — rtk-wrapped commands" (accepted)
- **Date**: 2026-12-12

## Summary

The ADR-019 amendment is accepted (2026-12-12). Check its subcommand table on rtk v1.3.0
(full edition, "rtk a"), then teach `cda-hook` to judge `rtk <cmd …>` by the argv it runs and to be the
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

- The ADR's "To verify on v1.3.0" list; the subcommand and flag table is already in the
  ADR (from upstream docs).
- `cda-hook`: rtk table, mapping, refusals (pipeline management, `rtk-proxy`),
  `updatedInput` rewrite after allow, behind the rewrite gate (rendered config + pipeline
  allowlist per role).
- Both templates: `Bash(rtk *)` with the probe; no rtk hook in worker settings.
- Interactive Claude: the same rewrite through the existing `cda-hook` wiring (decided).
- Tests.

### Out of scope

- Packaging ([[../foam/board/rtk-package|rtk-package]]). Rendering the rtk configs,
  per-agent wiring and the baseline moved to this card (2026-12-12); their design is in
  [[PLAN-rtk-package]].
- `rtk init`; community pipelines, "cheaper model", `rtk-proxy` (off by decision).

## Technical approach

1. **Check the table** (blocking): on v1.3.0, compare `--help` with the ADR table; find
   the env or flag that points rtk at a config, the built-in pipeline names and the command
   that lists active pipelines. A contradiction goes back to the maintainer.
2. **Reuse rtk's mapping**: `rtk rewrite "<line>"`, stdout on exit 0 / 3 only. On workers,
   a line running `cat`, `head`, `tail` or `git show` is never rewritten.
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
   **Rewrite gate** ("rtk a"): rewrite only when the active rtk config is byte-identical
   to the one rendered for the role (worker: `$CDAMUX_HOME/rtk/<session>/`; interactive /
   orchestrator: the Nix-rendered one) and rtk lists no pipeline outside the role's
   allowlist; else no rewrite, one warning line. Pipeline-management forms and
   `rtk-proxy` are refused by the table in step 3.
5. **Templates**: add `Bash(rtk *)`; renderers (`worker.rs`, `agents.sh`) drop it unless
   the guard exits 2 on `rtk git push origin main`.

## Tasks

- [x] Subcommand table recorded in the ADR (upstream docs)
- [x] Maintainer accepts the amendment (2026-12-12)
- [ ] "To verify on v1.3.0" list settled
- [ ] Rewrite gate (config identity + pipeline list)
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
- [ ] `rtk init`, `rtk pipeline add github:u/r`, every other pipeline-management form,
      `rtk-proxy`, `rtk rtk git status`, unknown subcommand, unknown flag → refused
- [ ] Rewrite gate: config differs from the rendered one → no rewrite; rtk lists a
      community pipeline or "compress reads" on a worker → no rewrite; matching config →
      rewrite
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

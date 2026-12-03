# PLAN-460 — fix(orch): replace a mode-0444 worker push guard on re-spawn

- **Status**: implemented
- **PRD**: [[../prd/PRD-459-orch-run-liveness|PRD-459]]
- **GitHub**: [#460](https://github.com/chatondearu/ai-dev-kit/issues/460)
- **Date**: 2026-12-03

## Summary

The orch settings install copies the worker push guard into the run directory
on every spawn. When that file is mode `0444`, the copy fails with
`Permission denied` and later spawns never refresh the guard. The install must
replace the file anyway, and must not leave the installed guard mode `0444`.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-020-orch-run-liveness|ADR-020]] | Replace a `0444` destination; the installed guard is owner-writable |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] | The two template copies stay identical; do not change guard rules |

Do not violate accepted ADRs without superseding them.

## Scope

### In scope

- Settings install replaces an existing guard that the owner cannot write
- Installed mode is owner-writable (not `0444`) and the bytes match the template
- Regression test with a pre-seeded `0444` destination

### Out of scope

- Push-guard policy, allowlist, or template text
- The cdamux settings directory under `$CDAMUX_HOME` (different file, already replaced atomically)
- Any other file's mode

## Technical approach

The settings helper that copies the guard into the run directory is the seam.
Either remove or make writable the destination before the copy, or write a new
file and point the rendered settings at that path. The path recorded in the
settings is the one whose mode is checked.

## Tasks

- [x] A second install succeeds when the destination guard is mode `0444`
- [x] After install, that guard is owner-writable and its bytes equal the template
- [x] Settings still name that installed guard (a new filename is fine only if the settings follow it)
- [x] A test seeds mode `0444`, runs the install twice, and asserts mode plus bytes

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| A per-run filename leaves stale `0444` files behind | The settings must reference the new file; do not keep executing the stale one |
| `rm` of a directory symlink | Replace only the guard file the helper itself installed |

## Test plan

Seam: the settings-install function (public to the orch library tests).

- [x] Seed the destination as mode `0444` with different bytes; install; mode is not `0444`; bytes match the template; a second install still succeeds
- [x] Existing settings tests still pass (branch, default branch, reviewer verdict glob)

## Verification

- [x] `bash scripts/verify.sh`
- [x] No ADR-019 template drift between the two guard copies

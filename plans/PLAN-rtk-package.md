# PLAN — `cda.aitools.rtk`: package, per-agent wiring, token baseline

- **Status**: draft
- **PRD**: [[../prd/PRD-rtk|PRD rtk]]
- **Card**: [[../foam/board/rtk-package|rtk-package]] (blocked by rtk-guard-adr)
- **Date**: 2026-12-12

## Summary

Package a pinned rtk as a flake output and an opt-in `cda.aitools.rtk` option, document
the wiring per agent, and measure tokens on fluffmind with rtk off then on.

## Constraints (from ADRs)

| ADR | Constraint |
| --- | ---------- |
| [[../foam/decisions/ADR-001-host-tools-vs-kit|ADR-001]] | `install.sh` never installs rtk |
| [[../foam/decisions/ADR-003-cda-aitools|ADR-003]] | Opt-in module, off by default; NixOS and nix-darwin share the core |
| [[../foam/decisions/ADR-019-worker-permission-boundary|ADR-019]] (rtk amendment, once accepted) | Workers reach rtk only through `cda-hook`; no rtk hook in worker settings |

## Scope

### In scope

- `aitools/nix/rtk-package.nix` (pinned; model: `coolify-cli-package.nix`, or
  `buildRustPackage` from a tag; or nixpkgs if current: PRD open question 4).
- `packages.rtk` flake output; `cda.aitools.rtk.enable` (+ `installMethod` like coolify).
- Per-agent wiring table in `aitools/README.md` and `cdamux/docs/client-parity.md`.
- Baseline method and results.

### Out of scope

- Guard changes (card `rtk-guard-adr`).
- `install.sh` changes.

## Technical approach

**Wiring per agent** (rows to verify against the pinned rtk):

| Client | Interactive | Worker |
| ------ | ----------- | ------ |
| claude | rtk hook via the cdamux-hooks activation, or `cda-hook` rewrite (PRD Q5) | `cda-hook` rewrite only (amendment) |
| codex | unknown: rtk hook support to check | `codex-guard` maps `rtk` lines; binary outside sandbox-writable dirs; rtk writes off or in worker temp dir |
| grok | unknown | as codex (cdamux OS sandbox) |
| cursor | unknown | refused worker client (ADR-019 (b)); no change |
| opencode | unknown | refused worker client; no change |
| antigravity | unknown | refused worker client; no change |

**Baseline method** (fluffmind):

1. Fix one fluffmind commit and a task set of 3–5 worker specs that read and test
   (e.g. "run the parity tests and summarize failures", "list changed files and explain").
2. Run each spec as a cdamux worker twice: rtk off, rtk on; same model and tier.
3. Sum `usage` (input, cache read, cache creation, output tokens) from each session
   transcript JSONL; also record tool-result bytes and `rtk gain` output.
4. Record per task: tokens off / on, delta, task success (same result?).
5. Results: `foam/research/rtk-baseline-<date>.md` (PRD open question 6).

## Tasks

- [ ] Package + flake output + module option
- [ ] Wiring table filled from the pinned release
- [ ] Sandboxed client check (binary path, rtk writes)
- [ ] Baseline runs and record

## Risks & mitigations

| Risk | Mitigation |
| ---- | ---------- |
| Upstream release churn | Pin version + hashes; bump like coolify |
| rtk self-update fights the store binary | Disable or document, like `coolify update` |
| Baseline noise (model variance) | Same commit, same specs, ≥2 runs per side if budget allows; report the spread |

## Test plan

- [ ] `nix build .#rtk` and `rtk --version`
- [ ] Module eval with `rtk.enable = true` on NixOS and darwin configs (eval only)
- [ ] `install.sh` dry run lists no rtk step

## Verification

- [ ] `bash scripts/verify.sh`
- [ ] `cda-review` on the diff
